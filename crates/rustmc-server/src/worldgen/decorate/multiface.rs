//! Blocks that cling to faces, and how they spread.
//!
//! Why: glow lichen and sculk veins share one spreading rule: round an inner
//! corner, along a wall, or round an outer corner; sculk adds conditions.
//! Done: attaching and spreading for both. Not done: nothing known.
//!
//! Sources: minecraft.wiki `Glow Lichen`, `Sculk Vein`, `Sculk`.

use super::cave::shuffle;
use super::feature::Pos;
use super::plants::Plants;
use super::provider::direction_name;
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::{BlockTable, Region, State};

pub fn side(direction: Direction, (x, y, z): Pos) -> Pos {
    direction.offset(x, y, z)
}

pub fn read(region: &Region<'_>, (x, y, z): Pos) -> State {
    region.get(x, y, z)
}

pub fn write(region: &mut Region<'_>, (x, y, z): Pos, state: State) -> bool {
    region.set(x, y, z, state)
}

/// The bit of a direction in a set of faces.
pub fn bit(direction: Direction) -> usize {
    1 << direction as usize
}

const WATER_BIT: usize = 1 << 6;
/// All six faces.
pub const ALL_FACES: usize = WATER_BIT - 1;

/// A block that clings to faces, with the state of every combination.
#[derive(Debug)]
pub struct Faces {
    /// States by bits of [`Direction::ALL`] and bit 6 for water.
    states: Vec<State>,
    pub members: StateSet,
    /// Blocks veins keep away from; none for lichen.
    sculk: Option<StateSet>,
}

impl Faces {
    pub fn new(blocks: &BlockTable, name: &str) -> Result<Self, String> {
        let default = blocks
            .default_state(name)
            .ok_or_else(|| format!("unknown block {name}"))?;
        let on = |bits: usize, flag: usize| if bits & flag != 0 { "true" } else { "false" };
        let states = (0..WATER_BIT * 2)
            .map(|bits| {
                let faced = Direction::ALL.into_iter().fold(default, |state, way| {
                    blocks.with(state, direction_name(way), on(bits, bit(way)))
                });
                blocks.with(faced, "waterlogged", on(bits, WATER_BIT))
            })
            .collect();
        Ok(Self {
            states,
            members: blocks.states_of(&[name]),
            sculk: (name == "minecraft:sculk_vein")
                .then(|| blocks.states_of(&["minecraft:sculk", "minecraft:sculk_catalyst"])),
        })
    }

    /// The faces a state covers, none when it is another block.
    pub fn bits(&self, state: State) -> Option<usize> {
        if !self.members.contains(state) {
            return None;
        }
        self.states.iter().position(|other| *other == state)
    }

    /// The state covering the given faces in place of `old`.
    pub fn covering(&self, blocks: &BlockTable, old: State, faces: usize) -> State {
        let wet = blocks.has_water(old);
        self.states[faces & ALL_FACES | if wet { WATER_BIT } else { 0 }]
    }

    /// The state after attaching to one more face of a position, if there is
    /// a full face and it is not taken yet.
    pub fn attach(
        &self,
        region: &Region<'_>,
        plants: &Plants,
        at: Pos,
        face: Direction,
    ) -> Option<State> {
        let old = read(region, at);
        let faces = self.bits(old).unwrap_or(0);
        if faces & bit(face) != 0 || !plants.is_sturdy(read(region, side(face, at))) {
            return None;
        }
        Some(self.covering(region.blocks, old, faces | bit(face)))
    }

    /// Whether the block at `to` may give way when spreading from `from`.
    fn gives_way(
        &self,
        region: &Region<'_>,
        plants: &Plants,
        from: Pos,
        to: Pos,
        face: Direction,
    ) -> bool {
        let blocks = region.blocks;
        let state = read(region, to);
        let free = blocks.is_air(state)
            || self.members.contains(state)
            || blocks.is_liquid(state) && blocks.has_water(state);
        let Some(sculk) = &self.sculk else {
            return free;
        };
        let apart = (from.0 - to.0).abs() + (from.1 - to.1).abs() + (from.2 - to.2).abs();
        let blocked = apart == 2 && plants.is_sturdy(read(region, side(face.opposite(), from)));
        !sculk.contains(read(region, side(face, to)))
            && !blocked
            && !blocks.has_lava(state)
            && (free || blocks.is_replaceable(state))
    }

    /// Spreads from one face of a position towards one direction. `source`
    /// are the faces held there, or none when another block is the source.
    pub fn spread(
        &self,
        region: &mut Region<'_>,
        plants: &Plants,
        (at, source): (Pos, Option<usize>),
        face: Direction,
        way: Direction,
        in_place_only: bool,
    ) -> bool {
        if way == face || way == face.opposite() {
            return false;
        }
        if let Some(held) = source
            && (held & bit(face) == 0 || held & bit(way) != 0)
        {
            return false;
        }
        let along = side(way, at);
        let targets = [
            (at, way),
            (along, face),
            (side(face, along), way.opposite()),
        ];
        let count = if in_place_only { 1 } else { targets.len() };
        for (to, on) in targets.into_iter().take(count) {
            if self.gives_way(region, plants, at, to, on)
                && let Some(state) = self.attach(region, plants, to, on)
            {
                return write(region, to, state);
            }
        }
        false
    }

    /// Spreads from every face towards every direction; true when anything
    /// grew.
    pub fn spread_all(
        &self,
        region: &mut Region<'_>,
        plants: &Plants,
        at: Pos,
        in_place_only: bool,
    ) -> bool {
        let source = self.bits(read(region, at));
        let mut any = false;
        for face in Direction::ALL {
            for way in Direction::ALL {
                any |= self.spread(region, plants, (at, source), face, way, in_place_only);
            }
        }
        any
    }

    /// Spreads from a face in the first of the shuffled directions with room.
    pub fn spread_once(
        &self,
        region: &mut Region<'_>,
        plants: &Plants,
        random: &mut DecorationRandom,
        at: Pos,
        face: Direction,
    ) -> bool {
        let mut ways = Direction::ALL;
        shuffle(&mut ways, random);
        let source = self.bits(read(region, at));
        ways.into_iter()
            .any(|way| self.spread(region, plants, (at, source), face, way, false))
    }
}
