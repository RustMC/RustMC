//! The plain features: single blocks, disks, springs, columns and boulders.
//!
//! Why: grass, flowers, sugar cane, kelp, sand and clay patches and water
//! springs are all made of these few shapes.
//! Done: `simple_block`, `disk`, `spring_feature`, `block_column` and
//! `block_blob`. Not done: scheduled ticks after placing.
//!
//! Sources: minecraft.wiki `Disk (feature)`, `Spring (feature)`, `Cave Vines
//! (feature)`, `Forest Rock`; the older `vanilla::feature` engine.

use std::sync::Arc;

use serde_json::Value;

use super::feature::{Placer, Pos};
use super::plants::Plants;
use super::predicate::Predicate;
use super::provider::{IntProvider, Loader, StateProvider, direction, int_or, need};
use crate::worldgen::State;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::MIN_Y;

/// One state where it can live.
#[derive(Debug)]
pub struct SimpleBlock {
    plants: Arc<Plants>,
    state: StateProvider,
}

impl SimpleBlock {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            state: StateProvider::parse(need(value, "to_place")?, loader)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        self.state
            .sample(placer.region, placer.random, at.0, at.1, at.2)
            .is_some_and(|state| self.plants.place(placer.region, placer.random, state, at))
    }
}

/// A flat disk replacing the blocks its target accepts.
#[derive(Debug)]
pub struct Disk {
    state: StateProvider,
    target: Predicate,
    radius: IntProvider,
    half_height: i32,
}

impl Disk {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            state: StateProvider::parse(need(value, "state_provider")?, loader)?,
            target: Predicate::parse(need(value, "target")?, loader)?,
            radius: IntProvider::parse(need(value, "radius")?)?,
            half_height: int_or(value, "half_height", 0)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let radius = self.radius.sample(placer.random);
        let mut any = false;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx * dx + dz * dz > radius * radius {
                    continue;
                }
                let (x, z) = (x + dx, z + dz);
                // From the top down, so that a state depending on the block
                // below sees the terrain and not the disk.
                for y in (y - self.half_height..=y + self.half_height).rev() {
                    if self.target.test(placer.region, x, y, z)
                        && let Some(state) =
                            self.state.sample(placer.region, placer.random, x, y, z)
                    {
                        any |= placer.region.set(x, y, z, state);
                    }
                }
            }
        }
        any
    }
}

/// A fluid source in a rock wall with one open side.
#[derive(Debug)]
pub struct Spring {
    state: State,
    rocks: i32,
    holes: i32,
    needs_floor: bool,
    valid: StateSet,
}

impl Spring {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        // The data names a fluid state; its source is the block's default.
        let fluid = need(value, "state")?;
        let name = fluid.as_str().or_else(|| fluid.get("id")?.as_str());
        Ok(Self {
            state: loader
                .blocks
                .default_state(name.ok_or("spring without a fluid")?)
                .ok_or("unknown fluid")?,
            rocks: int_or(value, "rock_count", 4)?,
            holes: int_or(value, "hole_count", 1)?,
            needs_floor: value
                .get("requires_block_below")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            valid: loader.blocks.holder_set(need(value, "valid_blocks")?),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let valid = |state: State| self.valid.contains(state);
        let here = region.get(x, y, z);
        let floor = region.get(x, y - 1, z);
        if !valid(region.get(x, y + 1, z))
            || (self.needs_floor && !valid(floor))
            || !(region.blocks.is_air(here) || valid(here))
        {
            return false;
        }
        let around = [
            region.get(x - 1, y, z),
            region.get(x + 1, y, z),
            region.get(x, y, z - 1),
            region.get(x, y, z + 1),
            floor,
        ];
        let count = |test: &dyn Fn(State) -> bool| {
            around.iter().filter(|state| test(**state)).count() as i32
        };
        count(&valid) == self.rocks
            && count(&|state| region.blocks.is_air(state)) == self.holes
            && region.set(x, y, z, self.state)
    }
}

/// Layers of blocks one after another along a direction.
#[derive(Debug)]
pub struct BlockColumn {
    step: Pos,
    allowed: Predicate,
    /// Whether a short space takes blocks away from the start, not the tip.
    keep_tip: bool,
    layers: Vec<(IntProvider, StateProvider)>,
}

/// Most layers a column can have; the data uses two.
const MAX_LAYERS: usize = 8;

impl BlockColumn {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let way = need(value, "direction")?.as_str().unwrap_or_default();
        let mut layers = Vec::new();
        for layer in need(value, "layers")?
            .as_array()
            .ok_or("layers is not a list")?
        {
            layers.push((
                IntProvider::parse(need(layer, "height")?)?,
                StateProvider::parse(need(layer, "provider")?, loader)?,
            ));
        }
        if layers.len() > MAX_LAYERS {
            return Err(format!("{} layers", layers.len()));
        }
        Ok(Self {
            step: direction(way)?.unit_vector(),
            allowed: Predicate::parse(need(value, "allowed_placement")?, loader)?,
            keep_tip: value
                .get("prioritize_tip")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            layers,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        let mut heights = [0i32; MAX_LAYERS];
        for (height, (layer, _)) in heights.iter_mut().zip(&self.layers) {
            *height = layer.sample(placer.random).max(0);
        }
        let total: i32 = heights.iter().sum();
        let along = |n: i32| {
            (
                at.0 + self.step.0 * n,
                at.1 + self.step.1 * n,
                at.2 + self.step.2 * n,
            )
        };
        // The blocks after the first are what must be free; one that is not
        // shortens the column by the whole rest.
        let free = (1..=total)
            .take_while(|n| {
                let (x, y, z) = along(*n);
                placer.region.contains(x, y, z) && self.allowed.test(placer.region, x, y, z)
            })
            .count() as i32;
        if free == 0 {
            return false;
        }
        let mut cut = if self.keep_tip { total - free } else { 0 };
        let mut next = 0;
        for (height, (_, provider)) in heights.iter().zip(&self.layers) {
            let skipped = cut.min(*height);
            cut -= skipped;
            for _ in 0..(height - skipped).min(free - next) {
                let (x, y, z) = along(next);
                if let Some(state) = provider.sample(placer.region, placer.random, x, y, z) {
                    placer.region.set(x, y, z, state);
                }
                next += 1;
            }
        }
        true
    }
}

/// A boulder of three overlapping blobs.
#[derive(Debug)]
pub struct BlockBlob {
    state: State,
    ground: Predicate,
}

/// Blobs a boulder is made of.
const BLOBS: usize = 3;

impl BlockBlob {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            state: loader.blocks.parse(need(value, "state")?)?,
            ground: Predicate::parse(need(value, "can_place_on")?, loader)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (mut x, mut y, mut z): Pos) -> bool {
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        // Boulders keep away from the bottom of the world.
        let lowest = MIN_Y + 3;
        while y > lowest && !self.ground.test(region, x, y - 1, z) {
            y -= 1;
        }
        if y <= lowest {
            return false;
        }
        for _ in 0..BLOBS {
            let rx = random.next_int_bounded(2);
            let ry = random.next_int_bounded(2);
            let rz = random.next_int_bounded(2);
            let radius = (rx + ry + rz) as f32 * 0.333 + 0.5;
            for dx in -rx..=rx {
                for dy in -ry..=ry {
                    for dz in -rz..=rz {
                        if (dx * dx + dy * dy + dz * dz) as f32 <= radius * radius {
                            region.set(x + dx, y + dy, z + dz, self.state);
                        }
                    }
                }
            }
            x += random.next_int_bounded(2) - 1;
            y -= random.next_int_bounded(2);
            z += random.next_int_bounded(2) - 1;
        }
        true
    }
}
