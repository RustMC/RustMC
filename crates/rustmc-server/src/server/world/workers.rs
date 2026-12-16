//! The chunk worker pool: loads or generates and encodes columns off the game
//! thread.
//!
//! Why: reading, generating and encoding are the expensive part of streaming;
//! the game loop only asks for positions and receives finished columns.
//! Done: a fixed pool sized by configuration, a bounded request queue, saved
//! columns loaded before anything is generated (a damaged one is served as
//! generated terrain and never saved), results delivered to the game loop's
//! inbox. Not done: nothing known.

use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use super::column::Column;
use super::store::ReadyChunk;
use super::terrain::{TerrainPalette, generate};
use crate::chunk_adapter::{RegistryTables, encode_chunk_body};
use crate::java_packets::play::clientbound::LEVEL_CHUNK_WITH_LIGHT;
use crate::net::framing::Packet;
use crate::server::connection::Event;
use crate::server::log;
use crate::storage::world_files::{StorageError, WorldFiles};
use crate::world::Generator;
use crate::worldgen::BlockTable;
use crate::worldgen::engine::{Engine, Lookup, Made, Saved, Settings};

/// Requests that may wait for a worker before `request` reports the queue
/// full; the store retries those positions on a later tick.
pub const REQUEST_QUEUE: usize = 1_024;

/// Chunks changed by players since the server started.
#[derive(Debug, Clone, Default)]
pub struct EditedChunks(Arc<Mutex<HashSet<(i32, i32)>>>);

impl EditedChunks {
    pub fn insert(&self, position: (i32, i32)) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(position);
    }

    pub fn contains(&self, position: (i32, i32)) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&position)
    }
}

/// Where columns come from: the world's saved chunks, else the generator.
pub struct ColumnSource {
    pub files: WorldFiles,
    pub generator: Generator,
    pub palette: TerrainPalette,
    pub tables: Arc<RegistryTables>,
}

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
        generate(self.generator, &self.palette, x, z)
    }
}

/// Handle to whatever makes columns: the simple generator's worker pool or
/// the vanilla chunk engine.
pub enum ChunkWorkers {
    Simple(SyncSender<(i32, i32)>),
    Vanilla(Engine),
}

impl ChunkWorkers {
    /// Starts `count` workers that send finished columns to `results`.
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
        Ok(Self::Simple(requests))
    }

    /// Queues a column; `false` when the queue is full.
    pub fn request(&self, position: (i32, i32)) -> bool {
        match self {
            Self::Simple(requests) => !matches!(
                requests.try_send(position),
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_))
            ),
            Self::Vanilla(engine) => {
                engine.ask(&[position]);
                true
            }
        }
    }

    /// Starts the vanilla engine on the official data below `data`.
    pub fn spawn_vanilla(
        count: usize,
        data: &Path,
        seed: i64,
        source: Arc<ColumnSource>,
        edited: EditedChunks,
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
        };
        let files = Arc::clone(&source);
        let lookup = move |x, z| match files.files.load_column(x, z, &files.tables) {
            Ok(Some(column)) => Lookup::Saved(Saved {
                cells: column.cells(),
                biomes: column
                    .biomes()
                    .iter()
                    .map(|id| u16::try_from(*id).unwrap_or(0))
                    .collect(),
            }),
            Ok(None) => Lookup::New,
            Err(error) => {
                log::event(
                    "chunk_load_failed",
                    &[("x", &x), ("z", &z), ("error", &error)],
                );
                Lookup::Damaged
            }
        };
        let deliver = move |made: Made| {
            let (x, z) = (made.x, made.z);
            // The engine may still hold the blocks from before an edit that
            // was since saved; the file is right then.
            let stale = edited.contains((x, z));
            let saved = stale
                .then(|| {
                    source
                        .files
                        .load_column(x, z, &source.tables)
                        .ok()
                        .flatten()
                })
                .flatten();
            let ready = match saved {
                Some(column) => ReadyChunk {
                    column,
                    packet: None,
                    damaged: false,
                },
                None => ReadyChunk {
                    column: Column::from_cells(x, z, &made.finished.cells, &made.finished.biomes),
                    packet: Some(Arc::new(Packet {
                        id: LEVEL_CHUNK_WITH_LIGHT,
                        body: made.packet,
                    })),
                    damaged: made.finished.damaged,
                },
            };
            // Fails only while the server shuts down.
            let _ = results.send(Event::ChunkReady(Box::new(ready)));
        };
        Engine::start(&settings, lookup, deliver).map(Self::Vanilla)
    }

    /// The block table of the vanilla engine, if that is what runs.
    pub fn vanilla_blocks(&self) -> Option<&Arc<BlockTable>> {
        match self {
            Self::Simple(_) => None,
            Self::Vanilla(engine) => Some(engine.blocks()),
        }
    }

    /// A column near the origin to spawn in, where the terrain has to be
    /// looked at to know.
    pub fn spawn_chunk(&self) -> Option<(i32, i32)> {
        match self {
            Self::Simple(_) => None,
            Self::Vanilla(engine) => Some(engine.spawn_chunk()),
        }
    }

    /// Gives up on requested columns; `false` if this generator cannot, whose
    /// queue is short instead.
    pub fn cancel(&self, positions: &[(i32, i32)]) -> bool {
        match self {
            Self::Simple(_) => false,
            Self::Vanilla(engine) => {
                engine.cancel(positions);
                true
            }
        }
    }
}

fn work(queue: &Mutex<Receiver<(i32, i32)>>, source: &ColumnSource, results: &SyncSender<Event>) {
    loop {
        // The receiver holds no invariant a panicking holder could break.
        let next = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok((x, z)) = next else {
            return;
        };
        // A damaged saved chunk is served as generated terrain so players are
        // not stuck, but marked so it is never saved over the damaged data.
        let (column, damaged) = match source.column(x, z) {
            Ok(column) => (column, false),
            Err(error) => {
                log::event(
                    "chunk_load_failed",
                    &[("x", &x), ("z", &z), ("error", &error)],
                );
                (source.generated(x, z), true)
            }
        };
        let packet = encode(&column, &source.tables);
        let ready = ReadyChunk {
            column,
            packet,
            damaged,
        };
        if results.send(Event::ChunkReady(Box::new(ready))).is_err() {
            return;
        }
    }
}

/// Encodes a column as a Level Chunk With Light packet.
pub fn encode(column: &Column, tables: &RegistryTables) -> Option<Arc<Packet>> {
    let adapter = column.to_adapter().ok()?;
    let body = encode_chunk_body(&adapter, tables).ok()?;
    Some(Arc::new(Packet {
        id: LEVEL_CHUNK_WITH_LIGHT,
        body,
    }))
}
