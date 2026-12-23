//! The chunk worker pool: loads or generates and encodes columns off the game
//! thread.
//!
//! Why: reading, generating and encoding are the expensive part of streaming;
//! the game loop only asks for positions and receives finished columns.
//! Done: a fixed pool sized by configuration, a bounded request queue, saved
//! columns loaded before anything is generated (a damaged one is served as
//! generated terrain and never saved), results delivered to the game loop's
//! inbox.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::SyncSender;
#[cfg(test)]
use std::sync::mpsc::{Receiver, TrySendError, sync_channel};
#[cfg(test)]
use std::sync::{Mutex, PoisonError};
#[cfg(test)]
use std::thread;

use super::column::Column;
#[cfg(test)]
use super::flat::{self, Flat};
use super::store::ReadyChunk;
use crate::chunk_adapter::{RegistryTables, encode_chunk_body};
use crate::java_packets::play::clientbound::LEVEL_CHUNK_WITH_LIGHT;
use crate::net::framing::{Packet, Reused};
use crate::protocol::ids::ProtocolIds;
use crate::server::connection::Event;
use crate::server::log;
use crate::storage::nbt::Tag;
#[cfg(test)]
use crate::storage::world_files::StorageError;
use crate::storage::world_files::WorldFiles;
use crate::worldgen::BlockTable;
use crate::worldgen::engine::{Engine, Lookup, Made, Saved, Settings};

/// Requests that may wait for a worker before `request` reports the queue
/// full; the store retries those positions on a later tick.
pub const REQUEST_QUEUE: usize = 1_024;

/// Where columns come from: the world's saved chunks, else the generator.
pub struct ColumnSource {
    pub files: WorldFiles,
    /// The ground of the tests.
    #[cfg(test)]
    pub flat: Flat,
    pub tables: Arc<RegistryTables>,
}

impl ColumnSource {
    /// The saved entities of a chunk. If they cannot be read, the
    /// chunk is served without them.
    fn saved_entities(&self, x: i32, z: i32) -> Vec<Tag> {
        let entities = self.files.load_entities((x, z)).unwrap_or_else(|error| {
            log::event(
                "entities_load_failed",
                &[("x", &x), ("z", &z), ("error", &error)],
            );
            None
        });
        entities.unwrap_or_default()
    }
}

#[cfg(test)]
impl ColumnSource {
    /// The saved column, or a freshly generated one if it was never saved.
    pub fn column(&self, x: i32, z: i32) -> Result<Column, StorageError> {
        match self.files.load_column(x, z, &self.tables)? {
            Some(column) => Ok(column),
            None => Ok(self.generated(x, z)),
        }
    }

    /// The generated column, ignoring any saved copy.
    pub fn generated(&self, x: i32, z: i32) -> Column {
        self.flat.column(x, z)
    }
}

/// Handle to whatever makes columns: the vanilla chunk engine, or in tests
/// a worker pool that hands out flat ground.
pub enum ChunkWorkers {
    #[cfg(test)]
    Flat(SyncSender<(i32, i32)>),
    Vanilla(Engine),
}

impl ChunkWorkers {
    /// Starts `count` workers (tests only) that send flat columns to
    /// `results`.
    #[cfg(test)]
    pub fn spawn(
        count: usize,
        source: Arc<ColumnSource>,
        results: SyncSender<Event>,
    ) -> std::io::Result<Self> {
        let (requests, queue) = sync_channel(REQUEST_QUEUE);
        let queue = Arc::new(Mutex::new(queue));
        for index in 0..count {
            let queue = Arc::clone(&queue);
            let source = Arc::clone(&source);
            let results = results.clone();
            thread::Builder::new()
                .name(format!("chunk-worker-{index}"))
                .spawn(move || work(&queue, &source, &results))?;
        }
        Ok(Self::Flat(requests))
    }

    /// Queues a column; `false` when the queue is full.
    pub fn request(&self, position: (i32, i32)) -> bool {
        match self {
            #[cfg(test)]
            Self::Flat(requests) => !matches!(
                requests.try_send(position),
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_))
            ),
            Self::Vanilla(engine) => {
                engine.ask(&[position]);
                true
            }
        }
    }

    /// Starts the vanilla engine on the official data below `data`. Chunks are
    /// made ready for connections that compress from `compression` bytes on.
    pub fn spawn_vanilla(
        count: usize,
        data: &Path,
        seed: i64,
        source: Arc<ColumnSource>,
        ids: &ProtocolIds,
        compression: Option<usize>,
        results: SyncSender<Event>,
    ) -> Result<Self, String> {
        let tables = Arc::clone(&source.tables);
        let settings = Settings {
            data,
            seed,
            workers: count,
            biome_id: &|name| {
                tables
                    .biome(name)
                    .ok()
                    .and_then(|id| u16::try_from(id).ok())
            },
            biome_count: tables.biome_count() as usize,
            block_entity_id: &|name| ids.block_entity_type_id(name),
        };
        let files = Arc::clone(&source);
        let lookup = move |x, z| match files.files.load_chunk(x, z, &files.tables) {
            Ok(Some(chunk)) => Lookup::Saved(saved(&chunk.column, chunk.block_entities)),
            Ok(None) => Lookup::New,
            Err(error) => {
                log::event(
                    "chunk_load_failed",
                    &[("x", &x), ("z", &z), ("error", &error)],
                );
                Lookup::Damaged
            }
        };
        let entities = source;
        let deliver = move |made: Made| {
            let finished = &made.finished;
            let mut column = Column::from_cells(made.x, made.z, &finished.cells, &finished.biomes);
            column.set_ticks(finished.block_ticks.clone(), finished.fluid_ticks.clone());
            column.set_signs(finished.signs.clone());
            column.set_shown(finished.shown.clone());
            let packet = Packet {
                id: LEVEL_CHUNK_WITH_LIGHT,
                body: made.packet,
            };
            let ready = ReadyChunk {
                column,
                packet: Some(Arc::new(Reused::compressed(packet, compression))),
                damaged: finished.damaged,
                saved: finished.saved,
                block_entities: Arc::clone(&finished.block_entities),
                entities: entities.saved_entities(made.x, made.z),
            };
            // Fails only while the server shuts down.
            let _ = results.send(Event::ChunkReady(Box::new(ready)));
        };
        Engine::start(&settings, lookup, deliver).map(Self::Vanilla)
    }

    /// The block table of the vanilla engine, if that is what runs.
    pub fn vanilla_blocks(&self) -> Option<&Arc<BlockTable>> {
        match self {
            #[cfg(test)]
            Self::Flat(_) => None,
            Self::Vanilla(engine) => Some(engine.blocks()),
        }
    }

    /// The chunk players spawned in with RustMC 0.3 and earlier.
    pub fn spawn_chunk(&self) -> Option<(i32, i32)> {
        match self {
            #[cfg(test)]
            Self::Flat(_) => None,
            Self::Vanilla(engine) => Some(engine.spawn_chunk()),
        }
    }

    /// Where the spawn of a new world should be, as a block column.
    pub fn search_spawn(&self) -> Option<(i32, i32)> {
        match self {
            #[cfg(test)]
            Self::Flat(_) => None,
            Self::Vanilla(engine) => Some(engine.search_spawn()),
        }
    }

    /// The sea level clients are told.
    pub fn sea_level(&self) -> i32 {
        match self {
            #[cfg(test)]
            Self::Flat(_) => flat::SEA_LEVEL,
            Self::Vanilla(engine) => engine.sea_level(),
        }
    }

    /// Passes on that an edited column was saved, with what its chests and
    /// furnaces hold now.
    pub fn saved(&self, column: &Column, block_entities: impl FnOnce() -> Vec<Tag>) {
        match self {
            #[cfg(test)]
            Self::Flat(_) => {}
            Self::Vanilla(engine) => {
                engine.saved((column.x, column.z), || saved(column, block_entities()))
            }
        }
    }

    /// Says how many players there are, who may all explore.
    pub fn set_players(&self, players: usize) {
        match self {
            #[cfg(test)]
            Self::Flat(_) => {}
            Self::Vanilla(engine) => engine.set_players(players),
        }
    }

    /// Gives up on requested columns; `false` if this generator cannot, whose
    /// queue is short instead.
    pub fn cancel(&self, positions: &[(i32, i32)]) -> bool {
        match self {
            #[cfg(test)]
            Self::Flat(_) => false,
            Self::Vanilla(engine) => {
                engine.cancel(positions);
                true
            }
        }
    }
}

/// A chunk in the engine's form.
fn saved(column: &Column, block_entities: Vec<Tag>) -> Saved {
    Saved {
        cells: column.cells(),
        biomes: column
            .biomes()
            .iter()
            .map(|id| u16::try_from(*id).unwrap_or(0))
            .collect(),
        block_ticks: column.block_ticks().to_vec(),
        fluid_ticks: column.fluid_ticks().to_vec(),
        signs: column.signs().clone(),
        shown: column.shown().clone(),
        block_entities: block_entities.into(),
    }
}

#[cfg(test)]
fn work(queue: &Mutex<Receiver<(i32, i32)>>, source: &ColumnSource, results: &SyncSender<Event>) {
    loop {
        // The receiver holds no invariant a panicking holder could break.
        let next = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((x, z)) = next else {
            return;
        };
        // A damaged saved chunk is served as generated terrain so players are
        // not stuck, but marked so it is never saved over the damaged data.
        let made = |damaged| (source.generated(x, z), Vec::new(), damaged, false);
        let (column, block_entities, damaged, saved) =
            match source.files.load_chunk(x, z, &source.tables) {
                Ok(Some(chunk)) => (chunk.column, chunk.block_entities, false, true),
                Ok(None) => made(false),
                Err(error) => {
                    log::event(
                        "chunk_load_failed",
                        &[("x", &x), ("z", &z), ("error", &error)],
                    );
                    made(true)
                }
            };
        let packet = encode(&column, &source.tables);
        let ready = ReadyChunk {
            column,
            packet,
            damaged,
            saved,
            block_entities: block_entities.into(),
            entities: source.saved_entities(x, z),
        };
        if results.send(Event::ChunkReady(Box::new(ready))).is_err() {
            return;
        }
    }
}

/// Encodes a column as a Level Chunk With Light packet.
pub fn encode(column: &Column, tables: &RegistryTables) -> Option<Arc<Reused>> {
    let adapter = column.to_adapter().ok()?;
    let body = encode_chunk_body(&adapter, tables).ok()?;
    Some(Arc::new(Reused::plain(Packet {
        id: LEVEL_CHUNK_WITH_LIGHT,
        body,
    })))
}
