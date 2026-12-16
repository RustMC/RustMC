//! Ground patches with plants on them, and trees standing on root columns.
//!
//! Why: lush caves and pale gardens are covered this way: moss or clay
//! spreads over a floor or ceiling, and plants grow on what it covered.
//! Done: `vegetation_patch`, its waterlogged variant and `root_system`, with
//! plants grown in the hash order the game walks covered blocks in. Not done:
//! nothing known.
//!
//! Sources: minecraft.wiki `Moss Block`, `Lush Caves`, `Rooted Dirt`,
//! `Configured feature`.

use std::sync::Arc;

use serde_json::Value;

use super::feature::{Placer, Pos};
use super::placement::Placed;
use super::plants::{Plants, SIDES};
use super::predicate::Predicate;
use super::provider::{IntProvider, Loader, StateProvider, float_or, int, int_or, need};
use crate::vanilla::feature::HeightmapKind;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::{Region, State};

/// Ground spread over a floor or ceiling, with plants.
#[derive(Debug)]
pub struct VegetationPatch {
    plants: Arc<Plants>,
    /// Where the surface is seen from open space: -1 floor, 1 ceiling.
    toward: i32,
    /// Sinks the patch under water where it is closed all around.
    water: Option<State>,
    depth: IntProvider,
    extra_bottom: f32,
    extra_edge: f32,
    range: i32,
    radius: IntProvider,
    replaceable: StateSet,
    ground: StateProvider,
    vegetation_chance: f32,
    vegetation: Placed,
}

impl VegetationPatch {
    pub fn parse(value: &Value, loader: &Loader<'_>, wet: bool) -> Result<Self, String> {
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            toward: match need(value, "surface")?.as_str() {
                Some("floor") => -1,
                Some("ceiling") => 1,
                other => return Err(format!("surface {other:?}")),
            },
            water: if wet {
                Some(loader.blocks.parse(&Value::from("minecraft:water"))?)
            } else {
                None
            },
            depth: IntProvider::parse(need(value, "depth")?)?,
            extra_bottom: float_or(value, "extra_bottom_block_chance", 0.0)?,
            extra_edge: float_or(value, "extra_edge_column_chance", 0.0)?,
            range: int(value, "vertical_range")?,
            radius: IntProvider::parse(need(value, "xz_radius")?)?,
            replaceable: loader.blocks.holder_set(need(value, "replaceable")?),
            ground: StateProvider::parse(need(value, "ground_state")?, loader)?,
            vegetation_chance: float_or(value, "vegetation_chance", 0.0)?,
            vegetation: Placed::parse(need(value, "vegetation_feature")?, loader),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        let mut covered = self.cover(placer, at);
        if let Some(water) = self.water {
            let region = &mut *placer.region;
            covered.retain(|&(x, y, z)| {
                let closed = |x: i32, y: i32, z: i32| self.plants.is_sturdy(region.get(x, y, z));
                closed(x, y - 1, z) && SIDES.iter().all(|(dx, dz)| closed(x + dx, y, z + dz))
            });
            for &(x, y, z) in &covered {
                region.set(x, y, z, water);
            }
        }
        in_hash_order(&mut covered);
        for &(x, y, z) in &covered {
            if self.vegetation_chance <= 0.0 || placer.random.next_float() >= self.vegetation_chance
            {
                continue;
            }
            if self.water.is_some() {
                // The plant stands in the water block itself.
                if self.vegetation.place(placer, x, y, z) {
                    let plant = placer.region.get(x, y, z);
                    let wet = self.plants.in_water(plant);
                    placer.region.set(x, y, z, wet);
                }
            } else {
                self.vegetation.place(placer, x, y - self.toward, z);
            }
        }
        !covered.is_empty()
    }

    /// Replaces the surface around a position; returns the surface blocks.
    fn cover(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> Vec<Pos> {
        let random = &mut *placer.random;
        let region = &mut *placer.region;
        let rx = self.radius.sample(random) + 1;
        let rz = self.radius.sample(random) + 1;
        let mut covered = Vec::new();
        for dx in -rx..=rx {
            for dz in -rz..=rz {
                let (edge_x, edge_z) = (dx.abs() == rx, dz.abs() == rz);
                if edge_x && edge_z
                    || (edge_x || edge_z)
                        && (self.extra_edge == 0.0 || random.next_float() > self.extra_edge)
                {
                    continue;
                }
                let (x, z) = (x + dx, z + dz);
                let open = |region: &Region<'_>, y: i32| region.blocks.is_air(region.get(x, y, z));
                let mut free = y;
                for _ in 0..self.range {
                    if !open(region, free) {
                        break;
                    }
                    free += self.toward;
                }
                for _ in 0..self.range {
                    if open(region, free) {
                        break;
                    }
                    free -= self.toward;
                }
                let surface = free + self.toward;
                if !open(region, free) || !self.plants.is_sturdy(region.get(x, surface, z)) {
                    continue;
                }
                let depth = self.depth.sample(random)
                    + i32::from(self.extra_bottom > 0.0 && random.next_float() < self.extra_bottom);
                if self.replace(region, random, (x, surface, z), depth) {
                    covered.push((x, surface, z));
                }
            }
        }
        covered
    }

    fn replace(
        &self,
        region: &mut Region<'_>,
        random: &mut crate::vanilla::random::DecorationRandom,
        (x, y, z): Pos,
        depth: i32,
    ) -> bool {
        let mut y = y;
        for n in 0..depth {
            let old = region.get(x, y, z);
            let Some(new) = self.ground.sample(region, random, x, y, z) else {
                return n != 0;
            };
            if region.blocks.same_block(old, new) {
                continue;
            }
            if !self.replaceable.contains(old) {
                return n != 0;
            }
            region.set(x, y, z, new);
            // Ground that was there already is not passed.
            y += self.toward;
        }
        true
    }
}

/// Sorts positions as a Java `HashSet` of block positions hands them out: by
/// bucket of a power-of-two table at most three quarters full, and in order
/// of insertion within a bucket.
fn in_hash_order(positions: &mut [Pos]) {
    let mut buckets = 16usize;
    while positions.len() * 4 > buckets * 3 {
        buckets *= 2;
    }
    let bucket = |(x, y, z): Pos| {
        let hash = z
            .wrapping_mul(31)
            .wrapping_add(y)
            .wrapping_mul(31)
            .wrapping_add(x) as u32;
        (hash ^ hash >> 16) as usize & (buckets - 1)
    };
    positions.sort_by_key(|at| bucket(*at));
}

/// A feature on the surface joined to a cave below by a column of roots.
#[derive(Debug)]
pub struct RootSystem {
    plants: Arc<Plants>,
    feature: Placed,
    position: Predicate,
    space: i32,
    allowed_water: i32,
    level_distance: i32,
    level_deviation: i32,
    column: i32,
    root_radius: i32,
    root_attempts: i32,
    root_replaceable: StateSet,
    root: StateProvider,
    hanging_radius: i32,
    hanging_span: i32,
    hanging_attempts: i32,
    hanging: StateProvider,
}

impl RootSystem {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            feature: Placed::parse(need(value, "feature")?, loader),
            position: Predicate::parse(need(value, "allowed_tree_position")?, loader)?,
            space: int(value, "required_vertical_space_for_tree")?,
            allowed_water: int(value, "allowed_vertical_water_for_tree")?,
            level_distance: int_or(value, "level_test_distance", 0)?,
            level_deviation: int_or(value, "max_level_deviation", 0)?,
            column: int(value, "root_column_max_height")?,
            root_radius: int(value, "root_radius")?.max(1),
            root_attempts: int(value, "root_placement_attempts")?,
            root_replaceable: loader.blocks.holder_set(need(value, "root_replaceable")?),
            root: StateProvider::parse(need(value, "root_state_provider")?, loader)?,
            hanging_radius: int(value, "hanging_root_radius")?.max(1),
            hanging_span: int(value, "hanging_roots_vertical_span")?.max(1),
            hanging_attempts: int(value, "hanging_root_placement_attempts")?,
            hanging: StateProvider::parse(need(value, "hanging_root_state_provider")?, loader)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        if !placer.region.blocks.is_air(placer.region.get(x, y, z)) {
            return false;
        }
        for top in y + 1..=y + self.column {
            if !self.fits(placer.region, (x, top, z)) {
                continue;
            }
            let below = placer.region.get(x, top - 1, z);
            if placer.region.blocks.has_lava(below) || !placer.region.blocks.is_solid(below) {
                return false;
            }
            if self.feature.place(placer, x, top, z) {
                self.column(placer, (x, y, z), top);
                self.hang(placer, (x, y, z));
                return true;
            }
        }
        false
    }

    /// Whether the feature may stand at a position: the predicate, free space
    /// above and level ground around.
    fn fits(&self, region: &mut Region<'_>, (x, y, z): Pos) -> bool {
        if !region.contains(x, y, z) || !self.position.test(region, x, y, z) {
            return false;
        }
        let blocks = region.blocks;
        let clear = (1..=self.space).all(|n| {
            let state = region.get(x, y + n, z);
            blocks.is_air(state) || n < self.allowed_water && blocks.has_water(state)
        });
        clear
            && (self.level_distance == 0
                || SIDES.iter().all(|(dx, dz)| {
                    let (x, z) = (x + dx * self.level_distance, z + dz * self.level_distance);
                    let ground = region.height(HeightmapKind::WorldSurfaceWg, x, z);
                    (ground - y).abs() <= self.level_deviation
                }))
    }

    fn column(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos, top: i32) {
        for y in y..top {
            for _ in 0..self.root_attempts {
                let mut spread = || {
                    placer.random.next_int_bounded(self.root_radius)
                        - placer.random.next_int_bounded(self.root_radius)
                };
                let (x, z) = (x + spread(), z + spread());
                if self.root_replaceable.contains(placer.region.get(x, y, z))
                    && let Some(state) = self.root.sample(placer.region, placer.random, x, y, z)
                {
                    placer.region.set(x, y, z, state);
                }
            }
        }
    }

    fn hang(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) {
        for _ in 0..self.hanging_attempts {
            let mut spread = |radius: i32| {
                placer.random.next_int_bounded(radius) - placer.random.next_int_bounded(radius)
            };
            let x = x + spread(self.hanging_radius);
            let y = y + spread(self.hanging_span);
            let z = z + spread(self.hanging_radius);
            let region = &mut *placer.region;
            if region.blocks.is_air(region.get(x, y, z))
                && self.plants.is_sturdy(region.get(x, y + 1, z))
                && let Some(state) = self.hanging.sample(region, placer.random, x, y, z)
                && self.plants.survives(region, state, x, y, z)
            {
                region.set(x, y, z, state);
            }
        }
    }
}
