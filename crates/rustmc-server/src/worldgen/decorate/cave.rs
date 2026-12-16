//! What grows on cave walls and floors: vines, lichen and magma.
//!
//! Why: these features look for a wall, floor or ceiling around a position
//! and attach to it.
//! Done: `vines`, `multiface_growth` and `underwater_magma`. Not done:
//! nothing known.
//!
//! Sources: minecraft.wiki `Vines`, `Glow Lichen`, `Sculk Vein`, `Magma
//! Block`, `Configured feature`.

use std::sync::Arc;

use serde_json::Value;

use super::feature::{Placer, Pos};
use super::multiface::{Faces, read, side};
use super::plants::{Plants, SIDES};
use super::provider::{Loader, direction_name, float_or, int, need};
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::{Region, State};

/// Shuffles as the game does: from the end, each with one draw.
pub fn shuffle<T>(items: &mut [T], random: &mut DecorationRandom) {
    for left in (2..=items.len()).rev() {
        items.swap(left - 1, random.next_int_bounded(left as i32) as usize);
    }
}

/// One vine on the first wall or ceiling around an empty block.
#[derive(Debug)]
pub struct Vines {
    plants: Arc<Plants>,
    /// The state hanging on each of [`Direction::ALL`]; none below.
    states: [Option<State>; 6],
}

impl Vines {
    pub fn new(loader: &Loader<'_>) -> Result<Self, String> {
        let vine = loader
            .blocks
            .default_state("minecraft:vine")
            .ok_or("no vine block")?;
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            states: Direction::ALL.map(|way| {
                (way != Direction::Down)
                    .then(|| loader.blocks.with(vine, direction_name(way), "true"))
            }),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        let region = &mut *placer.region;
        if !region.contains(at.0, at.1, at.2) || !region.blocks.is_air(read(region, at)) {
            return false;
        }
        for (way, state) in Direction::ALL.into_iter().zip(self.states) {
            let wall = read(region, side(way, at));
            if let Some(state) = state
                && (self.plants.is_sturdy(wall) || region.blocks.is_leaves(wall))
            {
                return region.set(at.0, at.1, at.2, state);
            }
        }
        false
    }
}

/// Glow lichen and sculk veins.
#[derive(Debug)]
pub struct MultifaceGrowth {
    plants: Arc<Plants>,
    faces: Faces,
    /// Faces it may start on, in the order they are shuffled from.
    ways: Vec<Direction>,
    ground: StateSet,
    spread: f32,
}

impl MultifaceGrowth {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let name = need(value, "block")?
            .as_str()
            .ok_or("block is not a name")?;
        let allowed = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
        let mut ways = Vec::new();
        if allowed("can_place_on_ceiling") {
            ways.push(Direction::Up);
        }
        if allowed("can_place_on_floor") {
            ways.push(Direction::Down);
        }
        if allowed("can_place_on_wall") {
            ways.extend([
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ]);
        }
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            faces: Faces::new(loader.blocks, name)?,
            ways,
            ground: loader.blocks.holder_set(need(value, "can_be_placed_on")?),
            spread: float_or(value, "chance_of_spreading", 0.5)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        if !placer.region.contains(at.0, at.1, at.2) || !self.is_open(placer.region, at, false) {
            return false;
        }
        let mut buffer = [Direction::Up; 6];
        let ways = self.shuffled(&mut buffer, None, placer.random);
        if self.attach(placer, at, ways) {
            return true;
        }
        for way in ways.iter().copied() {
            // The search looks at the direct neighbour only, however long its
            // range is: the game steps from the start every time.
            let mut buffer = [Direction::Up; 6];
            let others = self.shuffled(&mut buffer, Some(way.opposite()), placer.random);
            let next = side(way, at);
            if self.is_open(placer.region, next, true) && self.attach(placer, next, others) {
                return true;
            }
        }
        false
    }

    fn shuffled<'b>(
        &self,
        buffer: &'b mut [Direction; 6],
        except: Option<Direction>,
        random: &mut DecorationRandom,
    ) -> &'b [Direction] {
        let mut count = 0;
        for way in self.ways.iter().filter(|way| Some(**way) != except) {
            buffer[count] = *way;
            count += 1;
        }
        shuffle(&mut buffer[..count], random);
        &buffer[..count]
    }

    fn is_open(&self, region: &Region<'_>, at: Pos, or_itself: bool) -> bool {
        let state = read(region, at);
        region.blocks.is_air(state)
            || region.blocks.is_liquid(state) && region.blocks.has_water(state)
            || or_itself && self.faces.members.contains(state)
    }

    fn attach(&self, placer: &mut Placer<'_, '_>, at: Pos, ways: &[Direction]) -> bool {
        for face in ways.iter().copied() {
            if !self.ground.contains(read(placer.region, side(face, at))) {
                continue;
            }
            let Some(state) = self.faces.attach(placer.region, &self.plants, at, face) else {
                return false;
            };
            placer.region.set(at.0, at.1, at.2, state);
            if placer.random.next_float() < self.spread {
                self.faces
                    .spread_once(placer.region, &self.plants, placer.random, at, face);
            }
            return true;
        }
        false
    }
}

/// Magma in the floor under cave water.
#[derive(Debug)]
pub struct UnderwaterMagma {
    plants: Arc<Plants>,
    magma: State,
    range: i32,
    radius: i32,
    chance: f32,
}

impl UnderwaterMagma {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            magma: loader
                .blocks
                .default_state("minecraft:magma_block")
                .ok_or("no magma block")?,
            range: int(value, "floor_search_range")?,
            radius: int(value, "placement_radius_around_floor")?,
            chance: float_or(value, "placement_probability_per_valid_position", 0.0)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let blocks = region.blocks;
        let wet = |region: &Region<'_>, y: i32| blocks.has_water(region.get(x, y, z));
        if !wet(region, y) {
            return false;
        }
        let Some(floor) = (1..=self.range).map(|n| y - n).find(|y| !wet(region, *y)) else {
            return false;
        };
        let reach = -self.radius..=self.radius;
        let mut any = false;
        for dz in reach.clone() {
            for dy in reach.clone() {
                for dx in reach.clone() {
                    if placer.random.next_float() >= self.chance {
                        continue;
                    }
                    let (x, y, z) = (x + dx, floor + dy, z + dz);
                    let state = region.get(x, y, z);
                    let closed =
                        |x: i32, y: i32, z: i32| self.plants.is_sturdy(region.get(x, y, z));
                    if !blocks.is_air(state)
                        && !blocks.has_water(state)
                        && closed(x, y - 1, z)
                        && SIDES.iter().all(|(dx, dz)| closed(x + dx, y, z + dz))
                    {
                        any |= region.set(x, y, z, self.magma);
                        placer.bubbles.push((x, y + 1, z));
                    }
                }
            }
        }
        any
    }
}
