//! The game loop's chunk store: loaded columns, their shared encoded packets
//! and outstanding generation requests.
//!
//! Why: every player near a column receives the same packet, so it is
//! encoded once and shared; edits invalidate it.
//! Done: request de-duplication, packet sharing, tracking which columns
//! changed since they were last saved, unloading of saved columns nobody
//! views.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::column::{Column, SavedTick};
use super::workers::{ChunkWorkers, encode};
use crate::chunk_adapter::RegistryTables;
use crate::java_packets::play::clientbound::LEVEL_CHUNK_WITH_LIGHT;
use crate::net::framing::{Packet, Reused};
use crate::server::world::view::chunk_of_block;
use crate::storage::nbt::Tag;
use crate::storage::signs::Sign;
use crate::worldgen::BlockTable;
use crate::worldgen::chunk::CELLS;
use crate::worldgen::encode::{EncodeScratch, encode as encode_lit};
use crate::worldgen::light::{LightScratch, Shade, light_shades};

/// Columns that may wait to be made at once, for all players together: the
/// largest view of one player. The rest is asked for as these arrive.
const MAX_REQUESTED: usize = 65 * 65;

/// A column a worker finished.
#[derive(Debug)]
pub struct ReadyChunk {
    pub column: Column,
    pub packet: Option<Arc<Reused>>,
    /// The saved copy could not be read; this column must never be saved.
    pub damaged: bool,
    /// Read from the world's files, so it may hold block entities.
    pub saved: bool,
    /// What is in its saved chests, furnaces and the like.
    pub block_entities: Arc<[Tag]>,
    /// Its saved entities: items on the ground, animals, monsters and others.
    pub entities: Vec<Tag>,
}

struct Stored {
    column: Column,
    packet: Option<Arc<Reused>>,
    /// Changed since it was last saved: kept loaded until it is saved.
    dirty: bool,
    damaged: bool,
    /// Edited while damaged: never saved, so those edits live only in the
    /// journal, which must be kept and the column kept loaded.
    journal_only: bool,
    /// Differs from what the generator made or read.
    edited: bool,
    /// The packet's light is from before an edit in a chunk next to it.
    light_outdated: bool,
}

/// The eight positions around a chunk.
fn around((x, z): (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    (-1..=1)
        .flat_map(move |dz| (-1..=1).map(move |dx| (x + dx, z + dz)))
        .filter(move |near| *near != (x, z))
}

/// Loaded columns and pending requests.
pub struct ChunkStore {
    columns: HashMap<(i32, i32), Stored>,
    requested: HashSet<(i32, i32)>,
    workers: ChunkWorkers,
    tables: Arc<RegistryTables>,
    /// Present with the vanilla engine, whose packets carry real light.
    relight: Option<Relight>,
}

/// What it takes to light and encode a chunk again after an edit.
struct Relight {
    blocks: Arc<BlockTable>,
    light: LightScratch,
    packets: EncodeScratch,
    /// Stands in for neighbours that are not loaded: lets no light through.
    solid: Shade,
}

impl Relight {
    fn new(blocks: &Arc<BlockTable>, biome_count: usize) -> Option<Self> {
        let stone = blocks.default_state("minecraft:stone")?;
        Some(Self {
            light: LightScratch::default(),
            packets: EncodeScratch::new(blocks, biome_count),
            solid: Shade::of(blocks, &vec![stone; CELLS]),
            blocks: Arc::clone(blocks),
        })
    }

    fn packet(
        &mut self,
        columns: &HashMap<(i32, i32), Stored>,
        (x, z): (i32, i32),
    ) -> Option<Arc<Reused>> {
        let shades: [Option<Shade>; 9] = std::array::from_fn(|i| {
            let position = (x + i as i32 % 3 - 1, z + i as i32 / 3 - 1);
            let stored = columns.get(&position)?;
            Some(Shade::of(&self.blocks, &stored.column.cells()))
        });
        let around = std::array::from_fn(|i| shades[i].as_ref().unwrap_or(&self.solid));
        let light = light_shades(around, &mut self.light);
        let column = &columns.get(&(x, z))?.column;
        let biomes: Vec<u16> = column
            .biomes()
            .iter()
            .map(|id| u16::try_from(*id).unwrap_or(0))
            .collect();
        let mut body = Vec::new();
        encode_lit(
            &self.blocks,
            x,
            z,
            &column.cells(),
            &biomes,
            column.signs(),
            column.shown(),
            &light,
            &mut self.packets,
            &mut body,
        );
        body.shrink_to_fit();
        Some(Arc::new(Reused::plain(Packet {
            id: LEVEL_CHUNK_WITH_LIGHT,
            body,
        })))
    }
}

impl ChunkStore {
    pub fn new(workers: ChunkWorkers, tables: Arc<RegistryTables>) -> Self {
        let relight = workers
            .vanilla_blocks()
            .and_then(|blocks| Relight::new(blocks, tables.biome_count() as usize));
        Self {
            relight,
            columns: HashMap::new(),
            requested: HashSet::new(),
            workers,
            tables,
        }
    }

    /// Asks for a column unless it is loaded, already requested, or too many
    /// are; callers ask again until it is there.
    pub fn request(&mut self, position: (i32, i32)) {
        if self.requested.len() >= MAX_REQUESTED
            || self.columns.contains_key(&position)
            || self.requested.contains(&position)
        {
            return;
        }
        if self.workers.request(position) {
            self.requested.insert(position);
        }
    }

    /// The chunk players spawned in with RustMC 0.3 and earlier.
    pub fn spawn_chunk(&self) -> Option<(i32, i32)> {
        self.workers.spawn_chunk()
    }

    /// Where the climate says the spawn of a new world should be, as a block
    /// column, unless the world has no climate.
    pub fn search_spawn(&self) -> Option<(i32, i32)> {
        self.workers.search_spawn()
    }

    /// The sea level of the world.
    pub fn sea_level(&self) -> i32 {
        self.workers.sea_level()
    }

    /// Gives up on requested columns for which `viewed` is false, so that a
    /// player who travels faster than chunks are made leaves no work behind.
    pub fn cancel_unviewed(&mut self, viewed: impl Fn((i32, i32)) -> bool) {
        let unwanted: Vec<(i32, i32)> = self
            .requested
            .iter()
            .copied()
            .filter(|position| !viewed(*position))
            .collect();
        if !unwanted.is_empty() && self.workers.cancel(&unwanted) {
            for position in unwanted {
                self.requested.remove(&position);
            }
        }
    }

    /// Stores a finished column.
    pub fn insert(&mut self, ready: ReadyChunk) {
        let position = (ready.column.x, ready.column.z);
        self.requested.remove(&position);
        let beside_edit = self.relight.is_some()
            && around(position)
                .any(|near| self.columns.get(&near).is_some_and(|stored| stored.edited));
        self.columns.entry(position).or_insert(Stored {
            column: ready.column,
            packet: ready.packet,
            dirty: false,
            damaged: ready.damaged,
            journal_only: false,
            edited: false,
            light_outdated: beside_edit,
        });
    }

    /// The shared chunk packet, encoded again after an edit in it or beside
    /// it. Lighting it needs all chunks around: while one is missing, it is
    /// asked for and there is no packet yet.
    pub fn packet(&mut self, position: (i32, i32)) -> Option<Arc<Reused>> {
        let stored = self.columns.get(&position)?;
        if stored.packet.is_some() && !stored.light_outdated {
            return stored.packet.clone();
        }
        let packet = if self.relight.is_some() {
            let missing: Vec<_> = around(position)
                .filter(|near| !self.columns.contains_key(near))
                .collect();
            if !missing.is_empty() {
                for near in missing {
                    self.request(near);
                }
                return None;
            }
            self.relight.as_mut()?.packet(&self.columns, position)
        } else {
            encode(&stored.column, &self.tables)
        };
        let stored = self.columns.get_mut(&position)?;
        stored.packet.clone_from(&packet);
        stored.light_outdated = false;
        packet
    }

    pub fn column(&self, position: (i32, i32)) -> Option<&Column> {
        self.columns.get(&position).map(|s| &s.column)
    }

    /// Whether a column is currently loaded in memory.
    pub fn is_loaded(&self, position: (i32, i32)) -> bool {
        self.columns.contains_key(&position)
    }

    /// Marks a loaded, non-damaged column dirty so the next save writes it.
    pub fn mark_chunk_dirty(&mut self, position: (i32, i32)) {
        if let Some(stored) = self.columns.get_mut(&position)
            && !stored.damaged
        {
            stored.dirty = true;
        }
    }

    /// Stores pending scheduled ticks on a loaded column for persistence.
    pub fn set_column_ticks(
        &mut self,
        position: (i32, i32),
        block_ticks: Vec<SavedTick>,
        fluid_ticks: Vec<SavedTick>,
    ) {
        if let Some(stored) = self.columns.get_mut(&position) {
            stored.column.set_ticks(block_ticks, fluid_ticks);
        }
    }

    /// Positions of all currently dirty columns.
    pub fn dirty_positions(&self) -> Vec<(i32, i32)> {
        self.columns
            .iter()
            .filter(|(_, stored)| stored.dirty)
            .map(|(position, _)| *position)
            .collect()
    }

    /// Changes one block; returns the previous state, or `None` when the
    /// column is not loaded or the position is out of range.
    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: u32) -> Option<u32> {
        let stored = self
            .columns
            .get_mut(&(x.div_euclid(16), z.div_euclid(16)))?;
        let previous = stored.column.set(
            x.rem_euclid(16) as usize,
            y,
            z.rem_euclid(16) as usize,
            state,
        )?;
        if previous != state {
            let name = |state| {
                let key = self.tables.state_name(state)?;
                Some(key.split('[').next().unwrap_or(key))
            };
            if name(previous) != name(state) {
                stored.column.forget_shown((x, y, z));
            }
            stored.packet = None;
            stored.edited = true;
            if stored.damaged {
                stored.journal_only = true;
            } else {
                stored.dirty = true;
            }
            if self.relight.is_some() {
                for near in around((x.div_euclid(16), z.div_euclid(16))) {
                    if let Some(stored) = self.columns.get_mut(&near) {
                        stored.light_outdated = true;
                    }
                }
            }
        }
        Some(previous)
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.column((x.div_euclid(16), z.div_euclid(16)))?.get(
            x.rem_euclid(16) as usize,
            y,
            z.rem_euclid(16) as usize,
        )
    }

    /// Replaces or removes what is written on the sign at `pos`, for the next
    /// save and for players who get the chunk later.
    pub fn set_sign(&mut self, pos: (i32, i32, i32), sign: Option<Sign>) {
        if let Some(stored) = self.columns.get_mut(&chunk_of_block(pos)) {
            stored.column.set_sign(pos, sign);
            stored.packet = None;
        }
        self.mark_dirty(pos.0, pos.2);
    }

    /// What is written on the sign at `pos`, if anything ever was.
    pub fn sign(&self, pos: (i32, i32, i32)) -> Option<&Sign> {
        self.column(chunk_of_block(pos))?.signs().get(&pos)
    }

    /// Marks the column containing `(x, z)` dirty so container content changes
    /// are written at the next save even when no block state changed.
    pub fn mark_dirty(&mut self, x: i32, z: i32) {
        if let Some(stored) = self.columns.get_mut(&(x.div_euclid(16), z.div_euclid(16))) {
            if stored.damaged {
                stored.journal_only = true;
            } else {
                stored.dirty = true;
            }
        }
    }

    /// Says how many players there are, for what the generator keeps ready.
    pub fn set_players(&self, players: usize) {
        self.workers.set_players(players);
    }

    /// Unloads saved columns for which `viewed` is false, returning the
    /// unloaded positions.
    pub fn unload_unviewed(&mut self, viewed: impl Fn((i32, i32)) -> bool) -> Vec<(i32, i32)> {
        let mut unloaded = Vec::new();
        self.columns.retain(|position, stored| {
            let keep = stored.dirty || stored.journal_only || viewed(*position);
            if !keep {
                unloaded.push(*position);
            }
            keep
        });
        unloaded
    }

    /// Whether the column at `position` is damaged and has edits, which only
    /// the journal records.
    pub fn is_journal_only(&self, position: (i32, i32)) -> bool {
        self.columns
            .get(&position)
            .is_some_and(|stored| stored.journal_only)
    }

    /// Whether a column is loaded or on its way.
    pub fn is_known(&self, position: (i32, i32)) -> bool {
        self.columns.contains_key(&position) || self.requested.contains(&position)
    }

    /// Columns changed since they were last saved.
    pub fn dirty_columns(&self) -> impl Iterator<Item = &Column> {
        self.columns
            .values()
            .filter(|stored| stored.dirty)
            .map(|stored| &stored.column)
    }

    /// Records that these columns now match their saved copies.
    /// `block_entities` tells what is in the chests and furnaces of a chunk.
    pub fn mark_saved(
        &mut self,
        positions: &[(i32, i32)],
        block_entities: impl Fn((i32, i32)) -> Vec<Tag>,
    ) {
        for position in positions {
            if let Some(stored) = self.columns.get_mut(position) {
                stored.dirty = false;
                self.workers
                    .saved(&stored.column, || block_entities(*position));
            }
        }
    }

    /// Loaded columns and their memory, for the load test and logs.
    pub fn stats(&self) -> (usize, usize) {
        let bytes = self.columns.values().map(|s| s.column.memory_bytes()).sum();
        (self.columns.len(), bytes)
    }
}

#[cfg(test)]
mod tests;
