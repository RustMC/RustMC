//! Explosions: which blocks they break, what those drop, and whom they hurt.
//!
//! Why: an explosion is held up by the blocks in its way, so a stone wall
//! protects what is behind it, and what a broken chest holds must fall out
//! and not vanish.
//! Done: rays from the middle, each weakened by the blast resistance of what it
//! passes; blocks broken as by hand, so windows close and contents drop; one
//! drop in as many as the power is; both halves of doors, beds and tall
//! plants; drops gathered into few stacks; bodies hurt and pushed (`blast`),
//! shielded by the shapes of blocks (`shapes`).
//! TODO: blocks that fall off when what holds them is gone,
//! such as torches; TNT, charged creepers and fire.
//!
//! Sources: minecraft.wiki `Explosion` (the rays); blast resistances, drops
//! and packets measured on the official 26.3 server
//! (docs/provenance/explosions.md).

pub(super) mod blast;
pub(super) mod shapes;

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use super::Game;
use super::digging::{base_block_name, block_hardness, is_water_state};
use crate::chunk_adapter::StateKind;
use crate::server::connection::ConnectionId;
use crate::server::placement;
use crate::vanilla::random::RandomSource;
use blast::Blast;

type BlockPos = (i32, i32, i32);

/// Rays go through the surface of a cube of this many points a side.
const RAY_GRID: i32 = 16;
/// The strength of a ray is the power times a number from here ...
const LEAST_STRENGTH: f32 = 0.7;
/// ... to this much more.
const STRENGTH_SPREAD: f32 = 0.6;
/// How far a ray goes from one step to the next, in blocks.
const STEP: f64 = 0.3;
/// What a ray loses with every step, also in air.
const STEP_LOSS: f32 = 0.225;
/// A block takes `(resistance + 0.3) * 0.3` from a ray with every step.
const RESISTANCE_OFFSET: f32 = 0.3;
const RESISTANCE_FACTOR: f32 = 0.3;
/// Blast resistance of water and lava, also around a waterlogged block.
const FLUID_RESISTANCE: f32 = 100.0;
/// Drops of one explosion are gathered into stacks up to this size.
const GATHERED_STACK: u32 = 16;
/// Lines of a value and the blocks that have it.
const RESISTANCES: &str = include_str!("explosion/blast_resistance.txt");

/// Blast resistance by block name, where it is not the hardness.
fn listed_resistances() -> &'static HashMap<&'static str, f32> {
    static LISTED: OnceLock<HashMap<&'static str, f32>> = OnceLock::new();
    LISTED.get_or_init(|| {
        let mut listed = HashMap::new();
        for line in RESISTANCES.lines().filter(|line| !line.starts_with('#')) {
            let mut words = line.split_whitespace();
            if let Some(value) = words.next().and_then(|value| value.parse().ok()) {
                listed.extend(words.map(|name| (name, value)));
            }
        }
        listed
    })
}

/// The blast resistance of a block state, given by its full name.
fn blast_resistance(state: &str) -> f32 {
    let block = base_block_name(state);
    let name = block.strip_prefix("minecraft:").unwrap_or(block);
    let listed = listed_resistances().get(name).copied();
    let own = listed.unwrap_or_else(|| block_hardness(block).max(0.0));
    if is_water_state(state) {
        own.max(FLUID_RESISTANCE)
    } else {
        own
    }
}

/// What stands in the way of a ray.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Obstacle {
    Air,
    /// A block with this blast resistance.
    Block(f32),
    /// The end of the world, or a chunk that is not loaded.
    Edge,
}

/// The positions, those of air too, that an explosion of `power` at `center`
/// reaches.
fn reached(
    center: [f64; 3],
    power: f32,
    random: &mut RandomSource,
    obstacle_at: impl Fn(BlockPos) -> Obstacle,
) -> BTreeSet<BlockPos> {
    let mut known: HashMap<BlockPos, Obstacle> = HashMap::new();
    let mut reached = BTreeSet::new();
    let last = RAY_GRID - 1;
    let on_surface = |i: i32| i == 0 || i == last;
    let along = |i: i32| f64::from(i) / f64::from(last) * 2.0 - 1.0;
    for i in 0..RAY_GRID * RAY_GRID * RAY_GRID {
        let (x, y, z) = (
            i / (RAY_GRID * RAY_GRID),
            i / RAY_GRID % RAY_GRID,
            i % RAY_GRID,
        );
        if !(on_surface(x) || on_surface(y) || on_surface(z)) {
            continue;
        }
        let direction = [along(x), along(y), along(z)];
        let length = direction.iter().map(|part| part * part).sum::<f64>().sqrt();
        let step = direction.map(|part| part / length * STEP);
        let mut at = center;
        let mut strength = power * (LEAST_STRENGTH + random.next_float() * STRENGTH_SPREAD);
        while strength > 0.0 {
            let [x, y, z] = at.map(|part| part.floor() as i32);
            let pos = (x, y, z);
            match *known.entry(pos).or_insert_with(|| obstacle_at(pos)) {
                Obstacle::Air => {}
                Obstacle::Block(resistance) => {
                    strength -= (resistance + RESISTANCE_OFFSET) * RESISTANCE_FACTOR;
                }
                Obstacle::Edge => break,
            }
            if strength > 0.0 {
                reached.insert(pos);
            }
            for (part, step) in at.iter_mut().zip(step) {
                *part += step;
            }
            strength -= STEP_LOSS;
        }
    }
    reached
}

/// What the blocks of an explosion drop, gathered into few stacks.
#[derive(Debug, Default)]
struct Drops(Vec<(String, u32, BlockPos)>);

impl Drops {
    /// Adds what the block at `pos` drops to stacks that have room. `max` is
    /// the greatest stack of `item`.
    fn add(&mut self, item: String, mut count: u32, max: u32, pos: BlockPos) {
        let room = max.min(GATHERED_STACK);
        for (_, have, _) in self.0.iter_mut().filter(|(name, ..)| *name == item) {
            if *have + count <= max {
                let moved = room.saturating_sub(*have).min(count);
                *have += moved;
                count -= moved;
            }
        }
        if count > 0 {
            self.0.push((item, count, pos));
        }
    }
}

impl Game {
    /// An explosion: bodies first, as the blocks it breaks still shield them.
    /// Returns how many positions it reached and how players are pushed.
    pub(super) fn explode(&mut self, blast: &Blast) -> (usize, HashMap<ConnectionId, [f64; 3]>) {
        let pushed = self.blast_bodies(blast);
        (self.explode_blocks(blast.center, blast.power), pushed)
    }

    /// Breaks the blocks an explosion of `power` at `center` reaches. Returns
    /// how many positions it reached, which clients are told.
    fn explode_blocks(&mut self, center: [f64; 3], power: f32) -> usize {
        let (store, tables) = (&self.store, &self.source.tables);
        let obstacle_at = |(x, y, z): BlockPos| {
            let Some(state) = store.block(x, y, z) else {
                return Obstacle::Edge;
            };
            match (tables.kind(state), tables.state_name(state)) {
                (Some(StateKind::Air), _) | (_, None) => Obstacle::Air,
                (_, Some(name)) => Obstacle::Block(blast_resistance(name)),
            }
        };
        let reached = reached(center, power, &mut self.random, obstacle_at);
        let count = reached.len();
        let mut blocks: Vec<BlockPos> = reached
            .into_iter()
            .filter(|pos| obstacle_at(*pos) != Obstacle::Air)
            .collect();
        // Which half of a door goes first decides what it drops.
        for i in (1..blocks.len()).rev() {
            let other = self.random.next_int_bounded(i as u32 + 1);
            blocks.swap(i, other as usize);
        }
        let mut drops = Drops::default();
        for pos in blocks {
            self.explode_block(pos, power, &mut drops);
        }
        for (item, count, pos) in drops.0 {
            self.spawn_loot(&item, count, pos);
        }
        count
    }

    /// Breaks the block at `pos` and, if it is half of something, the other
    /// half, which drops in full as it only lost its hold.
    fn explode_block(&mut self, pos: BlockPos, power: f32, drops: &mut Drops) {
        let Some(state) = self.store.block(pos.0, pos.1, pos.2) else {
            return;
        };
        if self.source.tables.kind(state) == Some(StateKind::Air) {
            return; // It went with its other half.
        }
        let partner = self.break_partner_of(pos, state);
        let (loot_pos, loot_state) =
            placement::loot_source(pos, state, partner, &self.source.tables);
        let odds = (loot_pos == pos).then_some(power);
        let loot = self.block_loot(loot_pos, loot_state, None, odds, true);
        if !self.set_block(pos, self.source.tables.air_state()) {
            return;
        }
        self.after_break(pos, state, partner, None);
        for (item, count) in loot {
            if let Some(max) = self.items.max_stack(&item) {
                drops.add(item, count, max.into(), pos);
            }
        }
    }
}

#[cfg(test)]
mod tests;
