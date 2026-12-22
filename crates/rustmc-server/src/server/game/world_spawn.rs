//! Where players appear in the world for the first time and after a death.
//!
//! Why: the place is chosen once, when the world is made, and then belongs to
//! the world; it must not move because a newer version searches differently.
//! Done: a new world gets the place the official server gives it, on dry
//! ground; it is kept in the level data, and the place of an official save is
//! used. Worlds of RustMC 0.3 and earlier, which never saved it, stay where
//! they were.
//! TODO: spreading players around the place (game rule `respawn_radius`),
//! `setworldspawn`, and telling clients where compasses point.
//!
//! Sources: minecraft.wiki `World spawn` (oldid 3937361: chunks within five of
//! the place the climate search found are looked at for solid ground that is
//! not under water); docs/provenance/world-spawn.md.

use std::sync::mpsc::Receiver;

use super::Game;
use crate::chunk_adapter::{OVERWORLD_MIN_Y, StateKind};
use crate::server::connection::Event;
use crate::server::placement::surfaces::is_solid;
use crate::server::world::column::{Column, MAX_Y};

/// Chunks around the one the search found that may hold the spawn instead.
const NEARBY: i32 = 5;

/// The middle of a block, where a player stands on it.
fn middle([x, y, z]: [i32; 3]) -> [f64; 3] {
    [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
}

impl Game {
    /// Sets the world's spawn: the saved one, or one chosen now.
    pub(super) fn settle_spawn(&mut self, events: &Receiver<Event>, later: &mut Vec<Event>) {
        if let Some(saved) = self.world_spawn {
            let chunk = (saved[0] >> 4, saved[2] >> 4);
            self.load([chunk], events, later);
            // Somebody may have built on it since.
            let ground = self.store.column(chunk).and_then(|column| {
                self.dry_top(column, (saved[0] & 15) as usize, (saved[2] & 15) as usize)
            });
            self.spawn = middle([saved[0], ground.unwrap_or(saved[1]), saved[2]]);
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
        self.world_spawn = Some(self.spawn.map(|at| at.floor() as i32));
        self.save_level();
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

    /// The height at which a player stands on the highest solid block of a
    /// block column, unless water or lava covers it.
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
            if name.contains("waterlogged=true") {
                return None;
            }
            if is_solid(name, &self.block_tags) {
                return Some(y + 1);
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
