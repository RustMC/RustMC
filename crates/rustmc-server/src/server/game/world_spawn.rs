//! Where players appear in the world for the first time and after a death.
//!
//! Why: the place is chosen once, when the world is made, and then belongs to
//! the world; it must not move because a newer version searches differently.
//! Done: a new world gets the place the official server gives it, on dry
//! ground; it is kept in the level data, and the place of an official save is
//! used. Worlds of RustMC 0.3 and earlier, which never saved it, stay where
//! they were.
//! Players are spread over the square around it, and compasses point at it.
//! TODO: the game rule `respawn_radius` and `setworldspawn`.
//!
//! Sources: minecraft.wiki `World spawn` (oldid 3937361: chunks within five of
//! the place the climate search found are looked at for solid ground that is
//! not under water); docs/provenance/world-spawn.md.

use std::sync::mpsc::Receiver;

use super::Game;
use super::animals::physics::is_passable_block;
use crate::chunk_adapter::{OVERWORLD_MIN_Y, StateKind};
use crate::server::connection::Event;
use crate::server::join::GameMode;
use crate::server::placement::surfaces::{Grip, holds};
use crate::server::placement::{Face, parse_state_key};
use crate::server::world::column::{Column, MAX_Y};
use crate::vanilla::feature::BlockTags;

/// Blocks around the spawn that players are spread over; the official game
/// rule `respawn_radius` has this value unless changed.
const RESPAWN_RADIUS: i32 = 10;

/// Chunks around the one the search found that may hold the spawn instead.
const NEARBY: i32 = 5;

/// The chunks players may appear in.
fn spawn_chunks([x, _, z]: [i32; 3]) -> impl Iterator<Item = (i32, i32)> {
    let span = |at: i32| ((at - RESPAWN_RADIUS) >> 4)..=((at + RESPAWN_RADIUS) >> 4);
    span(x).flat_map(move |cx| span(z).map(move |cz| (cx, cz)))
}

/// Whether players may be put on the block: its top is full and it holds no
/// water. A little lower than a block, like a dirt path, is not enough.
fn is_ground(state: &str, tags: &BlockTags) -> bool {
    let (block, _) = parse_state_key(state);
    if state.contains("waterlogged=true") {
        return false;
    }
    match block {
        // They hold a torch like full blocks but are lower.
        "minecraft:snow" | "minecraft:soul_sand" | "minecraft:mud" => false,
        _ => tags.contains("minecraft:leaves", block) || holds(state, Face::Up, Grip::Whole, tags),
    }
}

/// The middle of a block, where a player stands on it.
fn middle([x, y, z]: [i32; 3]) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
}

impl Game {
    /// Sets the world's spawn: the saved one, or one chosen now.
    pub(super) fn settle_spawn(&mut self, events: &Receiver<Event>, later: &mut Vec<Event>) {
        if let Some(saved) = self.world_spawn {
            self.load(spawn_chunks(saved), events, later);
            self.spawn = middle(saved);
            return;
        }
        if self.new_world {
            let Some((x, z)) = self.store.search_spawn() else {
                self.save_level();
                return;
            };
            let chosen = self.dry_ground_near((x >> 4, z >> 4), events, later);
            self.spawn = middle(chosen);
        } else if let Some(chunk) = self.store.spawn_chunk() {
            self.load([chunk], events, later);
            self.spawn = self.ground_in(chunk);
        } else {
            return;
        }
        let chosen = self.spawn.map(|at| at.floor() as i32);
        self.world_spawn = Some(chosen);
        self.save_level();
        self.load(spawn_chunks(chosen), events, later);
    }

    /// The chunks players may appear in. They stay loaded: somebody who joins
    /// cannot wait for them.
    pub(super) fn spawn_chunks(&self) -> Vec<(i32, i32)> {
        self.world_spawn
            .map(spawn_chunks)
            .into_iter()
            .flatten()
            .collect()
    }

    /// The block compasses point at.
    pub(super) fn compass_target(&self) -> [i32; 3] {
        self.world_spawn
            .unwrap_or_else(|| self.spawn.map(|at| at.floor() as i32))
    }

    /// Where a player appears who is new or has died: on random dry ground
    /// around the spawn, or on the spawn column if there is none. Adventure
    /// mode always means that column.
    pub(super) fn arrival(&mut self, mode: GameMode) -> [f64; 3] {
        let Some([x, y, z]) = self.world_spawn else {
            return self.spawn;
        };
        if mode != GameMode::Adventure {
            let around = -RESPAWN_RADIUS..=RESPAWN_RADIUS;
            let mut places: Vec<(i32, i32)> = around
                .clone()
                .flat_map(|dx| around.clone().map(move |dz| (x + dx, z + dz)))
                .collect();
            while !places.is_empty() {
                let pick = self.random.next_int_bounded(places.len() as u32) as usize;
                let (x, z) = places.swap_remove(pick);
                if let Some(y) = self.top(x, z, Self::dry_top) {
                    return middle([x, y, z]);
                }
            }
        }
        middle([x, self.top(x, z, Self::surface).unwrap_or(y), z])
    }

    /// Asks `look` about a block column of the world, if it is loaded.
    fn top(
        &self,
        x: i32,
        z: i32,
        look: impl Fn(&Self, &Column, usize, usize) -> Option<i32>,
    ) -> Option<i32> {
        let column = self.store.column((x >> 4, z >> 4))?;
        look(self, column, (x & 15) as usize, (z & 15) as usize)
    }

    /// The height above everything in a block column that is not thin, fluids
    /// included.
    fn surface(&self, column: &Column, x: usize, z: usize) -> Option<i32> {
        let tables = &self.source.tables;
        (OVERWORLD_MIN_Y..MAX_Y).rev().find_map(|y| {
            let state = column.get(x, y, z)?;
            let there = match tables.kind(state) {
                Some(StateKind::Air) => false,
                Some(StateKind::Fluid) => true,
                _ => !tables.state_name(state).is_some_and(is_passable_block),
            };
            there.then_some(y + 1)
        })
    }

    /// The first dry ground in `chunk` or, if it has none, in the chunks
    /// around it, nearer ones first; else the top of `chunk`'s corner.
    fn dry_ground_near(
        &mut self,
        chunk: (i32, i32),
        events: &Receiver<Event>,
        later: &mut Vec<Event>,
    ) -> [i32; 3] {
        let mut around: Vec<(i32, i32)> = (-NEARBY..=NEARBY)
            .flat_map(|dz| (-NEARBY..=NEARBY).map(move |dx| (dx, dz)))
            .collect();
        around.sort_by_key(|(dx, dz)| (dx.abs().max(dz.abs()), dx * dx + dz * dz));
        for (dx, dz) in around {
            let (cx, cz) = (chunk.0 + dx, chunk.1 + dz);
            self.load([(cx, cz)], events, later);
            let Some(column) = self.store.column((cx, cz)) else {
                continue;
            };
            let found = (0..16usize)
                .flat_map(|x| (0..16usize).map(move |z| (x, z)))
                .find_map(|(x, z)| self.dry_top(column, x, z).map(|y| (x, y, z)));
            if let Some((x, y, z)) = found {
                return [cx * 16 + x as i32, y, cz * 16 + z as i32];
            }
        }
        let [_, y, _] = self.ground_in(chunk);
        [chunk.0 * 16, y as i32, chunk.1 * 16]
    }

    /// The height at which a player stands on the highest block of a block
    /// column that is not thin, if that has a full top and no water in it.
    fn dry_top(&self, column: &Column, x: usize, z: usize) -> Option<i32> {
        let tables = &self.source.tables;
        for y in (OVERWORLD_MIN_Y..MAX_Y).rev() {
            let state = column.get(x, y, z)?;
            match tables.kind(state) {
                Some(StateKind::Air) => continue,
                Some(StateKind::Fluid) => return None,
                _ => {}
            }
            let name = tables.state_name(state)?;
            if !is_passable_block(name) {
                return is_ground(name, &self.block_tags).then_some(y + 1);
            }
        }
        None
    }

    /// A place to stand under open sky in a loaded chunk: on grass if there is
    /// any, else on solid ground, else on the water, and as near to the middle
    /// of the chunk as possible.
    fn ground_in(&self, (cx, cz): (i32, i32)) -> [f64; 3] {
        let Some(column) = self.store.column((cx, cz)) else {
            return self.spawn;
        };
        let tables = &self.source.tables;
        let mut best: Option<((u8, i32), [f64; 3])> = None;
        for (x, z) in (0..16).flat_map(|z| (0..16).map(move |x| (x, z))) {
            let top = (OVERWORLD_MIN_Y..MAX_Y).rev().find(|y| {
                column
                    .get(x as usize, *y, z as usize)
                    .is_some_and(|state| tables.kind(state) != Some(StateKind::Air))
            });
            let Some(y) = top else { continue };
            let Some(state) = column.get(x as usize, y, z as usize) else {
                continue;
            };
            let grass = tables
                .state_name(state)
                .is_some_and(|name| name.starts_with("minecraft:grass_block"));
            let ground = match tables.kind(state) {
                _ if grass => 0,
                Some(StateKind::Fluid) => 2,
                _ => 1,
            };
            let order = (ground, (x - 8) * (x - 8) + (z - 8) * (z - 8));
            if best.is_none_or(|(first, _)| order < first) {
                let place = |chunk: i32, local: i32| f64::from(chunk * 16 + local) + 0.5;
                best = Some((order, [place(cx, x), f64::from(y + 1), place(cz, z)]));
            }
        }
        best.map_or(self.spawn, |(_, position)| position)
    }
}

#[cfg(test)]
mod tests;
