//! Features that hollow the ground: lakes, geodes and monster rooms.
//!
//! Why: each checks the whole volume before it changes a block, so a lake
//! never leaks and a room always has a floor.
//! Done: `lake`, `geode` and the walls, chests and spawner of
//! `monster_room`. Not done: chest loot and the mob of the spawner, which are
//! block entity data.
//!
//! Sources: minecraft.wiki `Lake`, `Amethyst Geode`, `Monster Room`,
//! `Configured feature` (geode defaults).

use std::sync::Arc;

use serde_json::Value;

use super::feature::{Placer, Pos};
use super::plants::{Plants, SIDE_NAMES, SIDES};
use super::predicate::Predicate;
use super::provider::{
    IntProvider, Loader, StateProvider, blocks_in_order, direction_name, float_or, int_or, need,
};
use crate::vanilla::noise::{NoiseParameters, NormalNoise};
use crate::vanilla::random::LegacyRandom;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::MIN_Y;
use crate::worldgen::{Region, State};

/// Blocks along a lake's sides and its height; the upper half is air.
const LAKE_SIZE: i32 = 16;
const LAKE_HEIGHT: i32 = 8;
const LAKE_SURFACE: i32 = 4;
const LAKE_CELLS: usize = (LAKE_SIZE * LAKE_SIZE * LAKE_HEIGHT) as usize;

/// A pool of fluid with air above and a wall around.
#[derive(Debug)]
pub struct Lake {
    fluid: StateProvider,
    barrier: StateProvider,
    air: State,
    can_place: Predicate,
    can_fill: Predicate,
    can_wall: Predicate,
}

impl Lake {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let predicate = |key: &str| Predicate::parse(need(value, key)?, loader);
        Ok(Self {
            fluid: StateProvider::parse(need(value, "fluid")?, loader)?,
            barrier: StateProvider::parse(need(value, "barrier")?, loader)?,
            air: loader.blocks.parse(&Value::from("minecraft:cave_air"))?,
            can_place: predicate("can_place_feature")?,
            can_fill: predicate("can_replace_with_air_or_fluid")?,
            can_wall: predicate("can_replace_with_barrier")?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        // The position is the middle of the lake.
        let (x, y, z) = (x - LAKE_SIZE / 2, y - LAKE_SURFACE, z - LAKE_SIZE / 2);
        if y <= MIN_Y {
            return false;
        }
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        let mut hollow = [false; LAKE_CELLS];
        let cell = |dx: i32, dy: i32, dz: i32| ((dx * LAKE_SIZE + dz) * LAKE_HEIGHT + dy) as usize;
        // Four to seven ellipsoids joined together.
        for _ in 0..random.next_int_bounded(4) + 4 {
            let width = random.next_double() * 6.0 + 3.0;
            let height = random.next_double() * 4.0 + 2.0;
            let depth = random.next_double() * 6.0 + 3.0;
            let cx = random.next_double() * (16.0 - width - 2.0) + 1.0 + width / 2.0;
            let cy = random.next_double() * (8.0 - height - 4.0) + 2.0 + height / 2.0;
            let cz = random.next_double() * (16.0 - depth - 2.0) + 1.0 + depth / 2.0;
            for dx in 1..LAKE_SIZE - 1 {
                for dz in 1..LAKE_SIZE - 1 {
                    for dy in 1..LAKE_HEIGHT - 1 {
                        let a = (f64::from(dx) - cx) / (width / 2.0);
                        let b = (f64::from(dy) - cy) / (height / 2.0);
                        let c = (f64::from(dz) - cz) / (depth / 2.0);
                        if a * a + b * b + c * c < 1.0 {
                            hollow[cell(dx, dy, dz)] = true;
                        }
                    }
                }
            }
        }
        let is_shell = |dx: i32, dy: i32, dz: i32| {
            !hollow[cell(dx, dy, dz)]
                && ((dx < LAKE_SIZE - 1 && hollow[cell(dx + 1, dy, dz)])
                    || (dx > 0 && hollow[cell(dx - 1, dy, dz)])
                    || (dz < LAKE_SIZE - 1 && hollow[cell(dx, dy, dz + 1)])
                    || (dz > 0 && hollow[cell(dx, dy, dz - 1)])
                    || (dy < LAKE_HEIGHT - 1 && hollow[cell(dx, dy + 1, dz)])
                    || (dy > 0 && hollow[cell(dx, dy - 1, dz)]))
        };
        let cells = || {
            (0..LAKE_SIZE).flat_map(|dx| {
                (0..LAKE_SIZE).flat_map(move |dz| (0..LAKE_HEIGHT).map(move |dy| (dx, dy, dz)))
            })
        };
        let Some(fluid) = self.fluid.sample(region, random, x, y, z) else {
            return false;
        };
        for (dx, dy, dz) in cells() {
            let at = (x + dx, y + dy, z + dz);
            let shell = is_shell(dx, dy, dz);
            if shell {
                let state = region.get(at.0, at.1, at.2);
                let leaks = if dy >= LAKE_SURFACE {
                    region.blocks.is_liquid(state)
                } else {
                    !region.blocks.is_solid(state) && state != fluid
                };
                if leaks {
                    return false;
                }
            }
            if (shell || hollow[cell(dx, dy, dz)]) && !self.can_place.test(region, at.0, at.1, at.2)
            {
                return false;
            }
        }
        for (dx, dy, dz) in cells() {
            let (x, y, z) = (x + dx, y + dy, z + dz);
            if hollow[cell(dx, dy, dz)] && self.can_fill.test(region, x, y, z) {
                let state = if dy >= LAKE_SURFACE { self.air } else { fluid };
                region.set(x, y, z, state);
            }
        }
        let Some(barrier) = self.barrier.sample(region, random, x, y, z) else {
            return true;
        };
        if region.blocks.is_air(barrier) {
            return true;
        }
        for (dx, dy, dz) in cells() {
            let (x, y, z) = (x + dx, y + dy, z + dz);
            if is_shell(dx, dy, dz)
                && (dy < LAKE_SURFACE || random.next_int_bounded(2) != 0)
                && region.blocks.is_solid(region.get(x, y, z))
                && self.can_wall.test(region, x, y, z)
            {
                region.set(x, y, z, barrier);
            }
        }
        true
    }
}

/// The octave of the geode's ripple, and the strength the data writes for
/// single-octave noises everywhere.
const RIPPLE_OCTAVE: i32 = -4;
const RIPPLE_AMPLITUDE: f64 = 0.955_388_882_960_065;

/// Nested shells around a few points, often cracked open.
#[derive(Debug)]
pub struct Geode {
    filling: StateProvider,
    inner: StateProvider,
    alternate_inner: StateProvider,
    middle: StateProvider,
    outer: StateProvider,
    buds: Vec<State>,
    cannot_replace: StateSet,
    invalid: StateSet,
    invalid_threshold: i32,
    /// How far the filling and the three layers reach.
    reach: [f64; 4],
    crack_chance: f32,
    crack_size: f64,
    crack_offset: i32,
    noise: f64,
    bud_chance: f32,
    alternate_chance: f32,
    buds_need_alternate: bool,
    wall_distance: IntProvider,
    points: IntProvider,
    point_offset: IntProvider,
    extent: (i32, i32),
}

impl Geode {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let blocks = need(value, "blocks")?;
        let state = |key: &str| StateProvider::parse(need(blocks, key)?, loader);
        let none = Value::Null;
        let layers = value.get("layers").unwrap_or(&none);
        let crack = value.get("crack").unwrap_or(&none);
        let layer = |key: &str, default: f32| float_or(layers, key, default).map(f64::from);
        let numbers = |key: &str, min: i32, max: i32| match value.get(key) {
            Some(provider) => IntProvider::parse(provider),
            None => Ok(IntProvider::Uniform(min, max)),
        };
        let buds = blocks_in_order(need(blocks, "inner_placements")?, loader.blocks);
        if buds.is_empty() {
            return Err("no inner placements".to_owned());
        }
        Ok(Self {
            filling: state("filling_provider")?,
            inner: state("inner_layer_provider")?,
            alternate_inner: state("alternate_inner_layer_provider")?,
            middle: state("middle_layer_provider")?,
            outer: state("outer_layer_provider")?,
            buds,
            cannot_replace: loader.blocks.holder_set(need(blocks, "cannot_replace")?),
            invalid: loader.blocks.holder_set(need(blocks, "invalid_blocks")?),
            invalid_threshold: int_or(value, "invalid_blocks_threshold", 0)?,
            reach: [
                layer("filling", 1.7)?,
                layer("inner_layer", 2.2)?,
                layer("middle_layer", 3.2)?,
                layer("outer_layer", 4.2)?,
            ],
            crack_chance: float_or(crack, "generate_crack_chance", 1.0)?,
            crack_size: f64::from(float_or(crack, "base_crack_size", 2.0)?),
            crack_offset: int_or(crack, "crack_point_offset", 2)?,
            noise: f64::from(float_or(value, "noise_multiplier", 0.05)?),
            bud_chance: float_or(value, "use_potential_placements_chance", 0.35)?,
            alternate_chance: float_or(value, "use_alternate_layer0_chance", 0.0)?,
            buds_need_alternate: value
                .get("placements_require_layer0_alternate")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            wall_distance: numbers("outer_wall_distance", 4, 5)?,
            points: numbers("distribution_points", 3, 4)?,
            point_offset: numbers("point_offset", 1, 2)?,
            extent: (
                int_or(value, "min_gen_offset", -16)?.max(-16),
                int_or(value, "max_gen_offset", 16)?.min(16),
            ),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        let count = self.points.sample(random);
        let spread = f64::from(count) / f64::from(self.wall_distance.bounds().1.max(1));
        let inverse = |reach: f64| 1.0 / reach.sqrt();
        let filling = inverse(self.reach[0]);
        let inner = inverse(self.reach[1] + spread);
        let middle = inverse(self.reach[2] + spread);
        let outer = inverse(self.reach[3] + spread);
        let wider = if count > 3 { spread } else { 0.0 };
        let crack_edge = inverse(self.crack_size + random.next_double() / 2.0 + wider);
        let cracked = random.next_float() < self.crack_chance;
        let mut points: Vec<(Pos, f64)> = Vec::with_capacity(count.max(0) as usize);
        let mut invalid = 0;
        for _ in 0..count {
            let at = (
                x + self.wall_distance.sample(random),
                y + self.wall_distance.sample(random),
                z + self.wall_distance.sample(random),
            );
            let state = region.get(at.0, at.1, at.2);
            if region.blocks.is_air(state) || self.invalid.contains(state) {
                invalid += 1;
                if invalid > self.invalid_threshold {
                    return false;
                }
            }
            points.push((at, f64::from(self.point_offset.sample(random))));
        }
        let mut cracks: Vec<Pos> = Vec::new();
        if cracked {
            let side = count * 2 + 1;
            let (cx, cz) = match random.next_int_bounded(4) {
                0 => (side, 0),
                1 => (0, side),
                2 => (side, side),
                _ => (0, 0),
            };
            // Three heights make a tall slit rather than a round hole.
            cracks.extend([7, 5, 1].map(|up| (x + cx, y + up, z + cz)));
        }
        let shape = NoiseParameters {
            base_amplitude: RIPPLE_AMPLITUDE,
            ..NoiseParameters::new(RIPPLE_OCTAVE)
        };
        let ripple = NormalNoise::new(&shape).create_legacy(&mut LegacyRandom::new(placer.seed));
        let pull = |from: Pos, to: Pos, offset: f64| {
            let (a, b, c) = (from.0 - to.0, from.1 - to.1, from.2 - to.2);
            1.0 / (f64::from(a * a + b * b + c * c) + offset).sqrt()
        };
        let mut sprouts: Vec<Pos> = Vec::new();
        let around = self.extent.0..=self.extent.1;
        for dz in around.clone() {
            for dy in around.clone() {
                for dx in around.clone() {
                    let at = (x + dx, y + dy, z + dz);
                    let close: f64 = points
                        .iter()
                        .map(|(point, offset)| pull(at, *point, *offset))
                        .sum();
                    // The noise is at most about one, so far blocks skip it.
                    if close + self.noise * f64::from(count) * 1.5 < outer {
                        continue;
                    }
                    let noise = self.noise
                        * f64::from(ripple.get(f64::from(at.0), f64::from(at.1), f64::from(at.2)));
                    let close = close + noise * f64::from(count);
                    if close < outer {
                        continue;
                    }
                    let crack: f64 = cracks
                        .iter()
                        .map(|point| pull(at, *point, f64::from(self.crack_offset)) + noise)
                        .sum();
                    let provider = if (cracked && crack >= crack_edge && close < filling)
                        || close >= filling
                    {
                        &self.filling
                    } else if close >= inner {
                        let alternate = random.next_float() < self.alternate_chance;
                        if (!self.buds_need_alternate || alternate)
                            && random.next_float() < self.bud_chance
                        {
                            sprouts.push(at);
                        }
                        if alternate {
                            &self.alternate_inner
                        } else {
                            &self.inner
                        }
                    } else if close >= middle {
                        &self.middle
                    } else {
                        &self.outer
                    };
                    if !self.cannot_replace.contains(region.get(at.0, at.1, at.2))
                        && let Some(state) = provider.sample(region, random, at.0, at.1, at.2)
                    {
                        region.set(at.0, at.1, at.2, state);
                    }
                }
            }
        }
        let blocks = region.blocks;
        for at in sprouts {
            let bud = self.buds[random.next_int_bounded(self.buds.len() as i32) as usize];
            for way in Direction::ALL {
                let (x, y, z) = way.offset(at.0, at.1, at.2);
                let old = region.get(x, y, z);
                let wet = blocks.is_liquid(old) && blocks.has_water(old);
                if blocks.is_air(old) || wet {
                    let state = blocks.with(bud, "facing", direction_name(way));
                    let state =
                        blocks.with(state, "waterlogged", if wet { "true" } else { "false" });
                    region.set(x, y, z, state);
                    break;
                }
            }
        }
        true
    }
}

/// A cobblestone room with chests around a spawner.
#[derive(Debug)]
pub struct MonsterRoom {
    plants: Arc<Plants>,
    air: State,
    cobblestone: State,
    mossy: State,
    spawner: State,
    chest: State,
    protected: StateSet,
}

impl MonsterRoom {
    pub fn new(loader: &Loader<'_>) -> Result<Self, String> {
        let named = |name: &str| {
            loader
                .blocks
                .parse(&Value::from(format!("minecraft:{name}")))
        };
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            air: named("cave_air")?,
            cobblestone: named("cobblestone")?,
            mossy: named("mossy_cobblestone")?,
            spawner: named("spawner")?,
            chest: named("chest")?,
            protected: loader.blocks.tag("minecraft:features_cannot_replace"),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        /// The ceiling's height above the floor of the room.
        const CEILING: i32 = 4;
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        let half_x = random.next_int_bounded(2) + 2;
        let half_z = random.next_int_bounded(2) + 2;
        let (wall_x, wall_z) = (half_x + 1, half_z + 1);
        let solid = |region: &Region<'_>, x: i32, y: i32, z: i32| {
            region.blocks.is_solid(region.get(x, y, z))
        };
        let empty =
            |region: &Region<'_>, x: i32, y: i32, z: i32| region.blocks.is_air(region.get(x, y, z));
        let mut openings = 0;
        for dx in -wall_x..=wall_x {
            for dz in -wall_z..=wall_z {
                let (x, z) = (x + dx, z + dz);
                if !solid(region, x, y - 1, z) || !solid(region, x, y + CEILING, z) {
                    return false;
                }
                if (dx.abs() == wall_x || dz.abs() == wall_z)
                    && empty(region, x, y, z)
                    && empty(region, x, y + 1, z)
                {
                    openings += 1;
                }
            }
        }
        // A room opens onto a cave, but not onto a huge one.
        if !(1..=5).contains(&openings) {
            return false;
        }
        for dx in -wall_x..=wall_x {
            for dy in (-1..CEILING).rev() {
                for dz in -wall_z..=wall_z {
                    let (x, y, z) = (x + dx, y + dy, z + dz);
                    let state = region.get(x, y, z);
                    if self.protected.contains(state) {
                        continue;
                    }
                    let inside = dx.abs() != wall_x && dz.abs() != wall_z && dy != -1;
                    if inside || !solid(region, x, y - 1, z) {
                        region.set(x, y, z, self.air);
                    } else if region.blocks.is_solid(state) {
                        let mossy = dy == -1 && random.next_int_bounded(4) != 0;
                        region.set(x, y, z, if mossy { self.mossy } else { self.cobblestone });
                    }
                }
            }
        }
        // Two chests, three tries each, against exactly one wall.
        for _ in 0..2 {
            for _ in 0..3 {
                let x = x + random.next_int_bounded(half_x * 2 + 1) - half_x;
                let z = z + random.next_int_bounded(half_z * 2 + 1) - half_z;
                if !empty(region, x, y, z) {
                    continue;
                }
                let mut walls = SIDES
                    .iter()
                    .enumerate()
                    .filter(|(_, (dx, dz))| self.plants.is_sturdy(region.get(x + dx, y, z + dz)));
                if let (Some((wall, _)), None) = (walls.next(), walls.next()) {
                    let facing = SIDE_NAMES[(wall + 2) % SIDE_NAMES.len()];
                    let chest = region.blocks.with(self.chest, "facing", facing);
                    region.set(x, y, z, chest);
                    break;
                }
            }
        }
        region.set(x, y, z, self.spawner)
    }
}
