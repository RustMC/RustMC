//! One tree while it grows: what it may replace, its logs, roots and leaves.
//!
//! Why: trunks, foliage, roots and decorators all ask the same questions and
//! write through the same rules, and leaf distances need every leaf at once,
//! so leaves are collected first and written a single time.
//! Done: replaceability, logs written at once, leaves collected, sorted,
//! given their distance to the nearest log and written. Not done: leaves of
//! other trees that touch this one keep the distance they had.
//!
//! Sources: the 26.3 block tags `replaceable_by_trees` and `logs`;
//! minecraft.wiki `Leaves` (the distance rule).

use super::super::provider::{Loader, StateProvider};
use crate::vanilla::random::DecorationRandom;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::{Region, State};

/// Block position `(x, y, z)`.
pub type Pos = (i32, i32, i32);

/// Leaves further than this from a log decay; it is also the property's top.
pub const DECAY_DISTANCE: u8 = 7;

/// A horizontal direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Side {
    pub dx: i32,
    pub dz: i32,
    pub name: &'static str,
    /// The log axis along the direction.
    pub axis: &'static str,
}

const fn side(dx: i32, dz: i32, name: &'static str, axis: &'static str) -> Side {
    Side { dx, dz, name, axis }
}

/// The horizontal directions, clockwise from north.
pub const SIDES: [Side; 4] = [
    side(0, -1, "north", "z"),
    side(1, 0, "east", "x"),
    side(0, 1, "south", "z"),
    side(-1, 0, "west", "x"),
];

/// Index of a random horizontal direction in [`SIDES`].
pub fn random_side(random: &mut DecorationRandom) -> usize {
    random.next_int_bounded(SIDES.len() as i32) as usize
}

/// The opposite of a direction of [`SIDES`].
pub fn opposite(side: usize) -> usize {
    (side + 2) % SIDES.len()
}

/// A position moved by an offset.
pub fn moved((x, y, z): Pos, dx: i32, dy: i32, dz: i32) -> Pos {
    (x + dx, y + dy, z + dz)
}

/// Steps between two positions along the axes.
pub fn manhattan(a: Pos, b: Pos) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs()
}

/// The six neighbours of a block.
pub const NEIGHBOURS: [Pos; 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

/// The block classes of a tree, fixed when it is parsed.
#[derive(Debug, Clone)]
pub struct Rules {
    /// Air and what any part of a tree may replace.
    pub replaceable: StateSet,
    /// What logs may replace; mangrove logs pass more than others.
    pub trunk_through: StateSet,
    /// Vines, which stop trees that do not ignore them.
    pub vines: StateSet,
}

impl Rules {
    /// `extra` are the states logs also grow through.
    pub fn new(loader: &Loader<'_>, extra: Option<&StateSet>) -> Self {
        let blocks = loader.blocks;
        let tagged = blocks.tag("minecraft:replaceable_by_trees");
        Self {
            replaceable: loader.states(|state| blocks.is_air(state) || tagged.contains(state)),
            trunk_through: loader.states(|state| {
                blocks.is_air(state)
                    || tagged.contains(state)
                    || extra.is_some_and(|set| set.contains(state))
            }),
            vines: blocks.states_of(&["minecraft:vine"]),
        }
    }
}

/// A tree being placed.
pub struct Growth<'g, 'r> {
    pub region: &'g mut Region<'r>,
    pub random: &'g mut DecorationRandom,
    pub rules: &'g Rules,
    /// Written logs. Sorted from the bottom up once the trunk is complete.
    pub logs: Vec<Pos>,
    /// Written roots, sorted like the logs.
    pub roots: Vec<Pos>,
    /// Leaves with their states, not written before [`Growth::write_leaves`].
    pub leaves: Vec<(Pos, State)>,
}

impl<'g, 'r> Growth<'g, 'r> {
    pub fn new(
        region: &'g mut Region<'r>,
        random: &'g mut DecorationRandom,
        rules: &'g Rules,
    ) -> Self {
        Self {
            region,
            random,
            rules,
            logs: Vec::with_capacity(32),
            roots: Vec::new(),
            leaves: Vec::with_capacity(256),
        }
    }

    pub fn get(&self, (x, y, z): Pos) -> State {
        self.region.get(x, y, z)
    }

    pub fn set(&mut self, (x, y, z): Pos, state: State) -> bool {
        self.region.set(x, y, z, state)
    }

    pub fn is_air(&self, at: Pos) -> bool {
        self.region.blocks.is_air(self.get(at))
    }

    /// Whether a log may be written here.
    pub fn accepts_log(&self, at: Pos) -> bool {
        self.rules.trunk_through.contains(self.get(at))
    }

    /// Whether a trunk may pass here: where a log fits or one already is.
    pub fn passes(&self, at: Pos) -> bool {
        let state = self.get(at);
        self.rules.trunk_through.contains(state) || self.region.blocks.is_log(state)
    }

    pub fn sample(&mut self, provider: &StateProvider, (x, y, z): Pos) -> Option<State> {
        provider.sample(self.region, self.random, x, y, z)
    }

    /// Writes an upright log where one fits.
    pub fn log(&mut self, provider: &StateProvider, at: Pos) -> bool {
        self.log_along(provider, at, "y")
    }

    /// Writes a log lying along `axis` where one fits.
    pub fn log_along(&mut self, provider: &StateProvider, at: Pos, axis: &str) -> bool {
        if !self.accepts_log(at) {
            return false;
        }
        let Some(mut state) = self.sample(provider, at) else {
            return false;
        };
        if axis != "y" {
            state = self.region.blocks.with(state, "axis", axis);
        }
        if !self.set(at, state) {
            return false;
        }
        self.logs.push(at);
        true
    }

    /// Adds a leaf where one fits; repeated positions are sorted out later.
    pub fn leaf(&mut self, provider: &StateProvider, at: Pos) -> bool {
        let current = self.get(at);
        if !self.rules.replaceable.contains(current) || !self.region.contains(at.0, at.1, at.2) {
            return false;
        }
        let Some(mut state) = self.sample(provider, at) else {
            return false;
        };
        if self.region.blocks.has_water(current) {
            state = self.region.blocks.with(state, "waterlogged", "true");
        }
        self.leaves.push((at, state));
        true
    }

    /// Orders logs and roots from the bottom up, as the decorators expect.
    pub fn sort_wood(&mut self) {
        self.logs.sort_unstable_by_key(|&at| upwards(at));
        self.logs.dedup();
        self.roots.sort_unstable_by_key(|&at| upwards(at));
        self.roots.dedup();
    }

    /// Writes the collected leaves with their distance to the nearest log.
    /// With `prune`, leaves too far from every log are left out.
    pub fn write_leaves(&mut self, prune: bool) {
        self.leaves.sort_by_key(|&(at, _)| upwards(at));
        self.leaves.dedup_by_key(|leaf| leaf.0);
        let distances = leaf_distances(&self.logs, &self.leaves);
        let blocks = self.region.blocks;
        // Trees use one or two leaf blocks, so the property lookup of the
        // last one nearly always answers for the next.
        let mut known: Option<(State, [State; DECAY_DISTANCE as usize])> = None;
        for (&(at, state), &distance) in self.leaves.iter().zip(&distances) {
            if prune && distance >= DECAY_DISTANCE {
                continue;
            }
            let by_distance = match known {
                Some((of, states)) if of == state => states,
                _ => {
                    let states = ["1", "2", "3", "4", "5", "6", "7"]
                        .map(|d| blocks.with(state, "distance", d));
                    known = Some((state, states));
                    states
                }
            };
            let written = by_distance[usize::from(distance.clamp(1, DECAY_DISTANCE)) - 1];
            self.region.set(at.0, at.1, at.2, written);
        }
        if prune {
            let mut distance = distances.iter();
            self.leaves
                .retain(|_| distance.next().is_some_and(|d| *d < DECAY_DISTANCE));
        }
    }
}

/// Sort key: from the bottom up, then by z and x.
fn upwards((x, y, z): Pos) -> (i32, i32, i32) {
    (y, z, x)
}

/// Steps from each leaf to the nearest log through leaves, at most 7.
fn leaf_distances(logs: &[Pos], leaves: &[(Pos, State)]) -> Vec<u8> {
    let mut distances = vec![DECAY_DISTANCE; leaves.len()];
    let Some(&(first, _)) = leaves.first() else {
        return distances;
    };
    let (mut low, mut high) = (first, first);
    for &(x, y, z) in leaves.iter().map(|(at, _)| at) {
        low = (low.0.min(x), low.1.min(y), low.2.min(z));
        high = (high.0.max(x), high.1.max(y), high.2.max(z));
    }
    // A border of one cell holds the logs just outside the leaves and spares
    // the bounds checks of the spread.
    let (low, high) = (moved(low, -1, -1, -1), moved(high, 1, 1, 1));
    let size = |a: i32, b: i32| (b - a + 1) as usize;
    let (width, depth) = (size(low.0, high.0), size(low.2, high.2));
    let layer = width * depth;
    let index = |(x, y, z): Pos| {
        (y - low.1) as usize * layer + (z - low.2) as usize * width + (x - low.0) as usize
    };
    // Cells hold 1 + the leaf's number, 0 elsewhere and for settled leaves.
    let mut cells = vec![0u32; layer * size(low.1, high.1)];
    for (number, (at, _)) in leaves.iter().enumerate() {
        cells[index(*at)] = number as u32 + 1;
    }
    let inside = |&(x, y, z): &Pos| {
        (low.0..=high.0).contains(&x)
            && (low.1..=high.1).contains(&y)
            && (low.2..=high.2).contains(&z)
    };
    let mut edge: Vec<usize> = logs.iter().copied().filter(inside).map(index).collect();
    let mut next = Vec::with_capacity(leaves.len());
    for distance in 1..DECAY_DISTANCE {
        for &from in &edge {
            for to in [
                from.wrapping_sub(1),
                from + 1,
                from.wrapping_sub(width),
                from + width,
                from.wrapping_sub(layer),
                from + layer,
            ] {
                let Some(cell) = cells.get_mut(to).filter(|cell| **cell != 0) else {
                    continue;
                };
                distances[*cell as usize - 1] = distance;
                *cell = 0;
                next.push(to);
            }
        }
        std::mem::swap(&mut edge, &mut next);
        next.clear();
    }
    distances
}

/// Puts a list in random order.
pub fn shuffle<T>(list: &mut [T], random: &mut DecorationRandom) {
    for end in (1..list.len()).rev() {
        list.swap(end, random.next_int_bounded(end as i32 + 1) as usize);
    }
}
