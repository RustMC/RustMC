//! The chunk engine: worker threads turning requests into finished chunks.
//!
//! Why: the game loop asks for positions and must never wait. The engine
//! spreads the stages of all requested chunks over every core and hands back
//! blocks and ready-to-send packets.
//! Done: terrain, decoration, saved chunks in place of generated ones,
//! light, encoding and delivery.

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use super::blocks::{BlockTable, State};
use super::chunk::{MIN_Y, TerrainChunk, column, without_sky};
use super::decorate::Decorator;
use super::encode::{EncodeScratch, encode};
use super::light::{LightScratch, Shade, light_shades};
use super::region::{Decoration, REGION_CHUNKS, Region, merge};
use super::schedule::{Schedule, Stage, Task};
use super::terrain::{Terrain, TerrainWorker};
use crate::server::world::column::SavedTick;
use crate::storage::nbt::Tag;
use crate::storage::shown::Shown;
use crate::storage::signs::Signs;
use crate::vanilla::feature::BlockTags;

/// Finished pieces kept for chunks that may be asked for next to them, for one
/// player. Without enough of them the next row of chunks of a player who
/// explores makes the terrain beside it again.
const KEPT_PIECES: usize = 1_024;
/// The same for each further player, who may be somewhere else.
const KEPT_PER_PLAYER: usize = 512;
/// Most pieces kept, about 60 KB each, however many players there are.
const MOST_KEPT: usize = 8_192;

/// Pieces kept for this many players.
fn kept_for(players: usize) -> usize {
    let more = players.saturating_sub(1).saturating_mul(KEPT_PER_PLAYER);
    KEPT_PIECES.saturating_add(more).min(MOST_KEPT)
}

/// Rings of chunks around the origin searched for a place to spawn.
const SPAWN_SEARCH: i32 = 24;
/// Chunks from the origin within which every one is looked at. Beyond, every
/// [`SPAWN_STEP`]th in both directions has to do: joining waits for the search.
const SPAWN_NEAR: i32 = 3;
const SPAWN_STEP: i32 = 4;
/// Surfaces nobody should spawn on if there is anything else.
const FLUIDS: [&str; 2] = ["minecraft:water", "minecraft:lava"];

/// What an engine is built from.
pub struct Settings<'a> {
    /// Directory holding `data/` and `reports/` of the official generator.
    pub data: &'a Path,
    pub seed: i64,
    pub workers: usize,
    /// Network numbers of biomes by name, and how many the client knows.
    pub biome_id: &'a dyn Fn(&str) -> Option<u16>,
    pub biome_count: usize,
    /// Network numbers of block entity types by name.
    pub block_entity_id: &'a dyn Fn(&str) -> Option<u32>,
}

/// A chunk that was saved earlier.
pub struct Saved {
    /// Blocks in chunk cell order and network biome numbers.
    pub cells: Vec<State>,
    pub biomes: Vec<u16>,
    pub block_ticks: Vec<SavedTick>,
    pub fluid_ticks: Vec<SavedTick>,
    pub signs: Signs,
    /// What the other block entities of the saved chunk show.
    pub shown: Shown,
    /// What is in its chests, furnaces and the like, for the game to read.
    pub block_entities: Arc<[Tag]>,
}

/// What the save file says about a chunk.
pub enum Lookup {
    New,
    Saved(Saved),
    /// Unreadable: generated instead, and never to be written over.
    Damaged,
}

/// A chunk ready to play in.
pub struct Made {
    pub x: i32,
    pub z: i32,
    pub finished: Arc<Finished>,
    /// Body of the Level Chunk With Light packet.
    pub packet: Vec<u8>,
}

/// The final blocks of a chunk.
pub struct Finished {
    /// In chunk cell order, without the empty sections at the top.
    pub cells: Vec<State>,
    /// Network biome numbers.
    pub biomes: Vec<u16>,
    pub block_ticks: Vec<SavedTick>,
    pub fluid_ticks: Vec<SavedTick>,
    pub signs: Signs,
    /// As in [`Saved::shown`].
    pub shown: Shown,
    /// As in [`Saved::block_entities`].
    pub block_entities: Arc<[Tag]>,
    pub damaged: bool,
    /// Read from the world's files rather than generated.
    pub saved: bool,
    shade: Shade,
}

impl Finished {
    fn from_saved(blocks: &BlockTable, saved: Saved) -> Self {
        Self {
            shade: Shade::of(blocks, &saved.cells),
            cells: without_sky(&saved.cells),
            biomes: saved.biomes,
            block_ticks: saved.block_ticks,
            fluid_ticks: saved.fluid_ticks,
            signs: saved.signs,
            shown: saved.shown,
            block_entities: saved.block_entities,
            damaged: false,
            saved: true,
        }
    }
}

#[derive(Clone)]
enum Piece {
    Terrain(Arc<TerrainChunk>),
    Decoration(Arc<Decoration>),
    Finished(Arc<Finished>),
}

struct Progress {
    schedule: Schedule<Piece>,
    stopping: bool,
}

struct Shared {
    terrain: Terrain,
    decorator: Decorator,
    seed: i64,
    biome_ids: Vec<u16>,
    biome_count: usize,
    lookup: Box<dyn Fn(i32, i32) -> Lookup + Send + Sync>,
    deliver: Box<dyn Fn(Made) + Send + Sync>,
    state: Mutex<Progress>,
    work: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, Progress> {
        // Every change to the schedule completes before its lock is released.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Handle to the engine's workers; dropping it stops them.
pub struct Engine {
    shared: Arc<Shared>,
}

impl Engine {
    /// Loads the data and starts the workers. `lookup` finds saved chunks and
    /// `deliver` receives finished ones; both run on worker threads.
    pub fn start(
        settings: &Settings<'_>,
        lookup: impl Fn(i32, i32) -> Lookup + Send + Sync + 'static,
        deliver: impl Fn(Made) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let tags = BlockTags::load(settings.data).map_err(|error| error.to_string())?;
        let report = settings.data.join("reports").join("blocks.json");
        let mut blocks = BlockTable::load(&report, tags).map_err(|error| error.to_string())?;
        blocks.number_block_entities(settings.block_entity_id)?;
        let blocks = Arc::new(blocks);
        let terrain = Terrain::load(settings.data, blocks, settings.seed)?;
        let biome_ids = terrain
            .biomes
            .names
            .iter()
            .map(|name| {
                (settings.biome_id)(name).ok_or_else(|| format!("the client has no biome {name}"))
            })
            .collect::<Result<_, _>>()?;
        let decorator = Decorator::load(settings.data, &terrain.blocks, &terrain.biomes.names)?;
        let shared = Arc::new(Shared {
            terrain,
            decorator,
            seed: settings.seed,
            biome_ids,
            biome_count: settings.biome_count,
            lookup: Box::new(lookup),
            deliver: Box::new(deliver),
            state: Mutex::new(Progress {
                schedule: Schedule::new(kept_for(0)),
                stopping: false,
            }),
            work: Condvar::new(),
        });
        let engine = Self { shared };
        // Without a worker, requests would wait for ever.
        for index in 0..settings.workers.max(1) {
            let shared = Arc::clone(&engine.shared);
            thread::Builder::new()
                .name(format!("worldgen-{index}"))
                .spawn(move || run(&shared))
                .map_err(|error| error.to_string())?;
        }
        Ok(engine)
    }

    pub fn blocks(&self) -> &Arc<BlockTable> {
        &self.shared.terrain.blocks
    }

    /// The sea level the noise settings give.
    pub fn sea_level(&self) -> i32 {
        self.shared.terrain.sea_level()
    }

    /// Where the spawn of a new world should be, as a block column.
    pub fn search_spawn(&self) -> (i32, i32) {
        TerrainWorker::new(&self.shared.terrain).spawn()
    }

    /// The chunk players spawned in with RustMC 0.3 and earlier, for worlds
    /// that did not save it: the nearest looked at with grass in its middle,
    /// else the nearest not under water, else the origin.
    pub fn spawn_chunk(&self) -> (i32, i32) {
        let blocks = &self.shared.terrain.blocks;
        let mut worker = TerrainWorker::new(&self.shared.terrain);
        let mut dry = None;
        for ring in 0..SPAWN_SEARCH {
            let edge = (-ring..=ring).flat_map(|z| (-ring..=ring).map(move |x: i32| (x, z)));
            let looked_at = edge.filter(|(x, z)| {
                x.abs().max(z.abs()) == ring
                    && (ring <= SPAWN_NEAR || (x % SPAWN_STEP == 0 && z % SPAWN_STEP == 0))
            });
            for (x, z) in looked_at {
                let chunk = worker.generate(x, z);
                let top = i32::from(chunk.surface[column(8, 8)]) - 1;
                if top < MIN_Y {
                    continue;
                }
                let state = chunk.get(8, top, 8);
                if blocks.name(state) == "minecraft:grass_block" {
                    return (x, z);
                }
                if dry.is_none() && !FLUIDS.contains(&blocks.name(state)) {
                    dry = Some((x, z));
                }
            }
        }
        dry.unwrap_or((0, 0))
    }

    /// Gives up on chunks nobody wants any more. One that is being sent right
    /// now still arrives.
    pub fn cancel(&self, positions: &[(i32, i32)]) {
        let mut state = self.shared.state();
        for position in positions {
            state.schedule.cancel(*position);
        }
    }

    /// Says how many players there are, by which more or fewer pieces are kept.
    pub fn set_players(&self, players: usize) {
        self.shared.state().schedule.set_keep(kept_for(players));
    }

    /// Passes on that a chunk was saved with other blocks than it was made
    /// with. `saved` is only called if the engine still holds the old ones;
    /// otherwise it will read the file.
    pub fn saved(&self, (x, z): (i32, i32), saved: impl FnOnce() -> Saved) {
        if !self.shared.state().schedule.holds((x, z), Stage::Finish) {
            return;
        }
        let chunk = Finished::from_saved(self.blocks(), saved());
        self.shared.state().schedule.replace(
            (x, z),
            Stage::Finish,
            Piece::Finished(Arc::new(chunk)),
        );
    }

    /// Asks for chunks, most wanted first. Never blocks on generation.
    pub fn ask(&self, positions: &[(i32, i32)]) {
        let mut state = self.shared.state();
        for position in positions {
            state.schedule.ask(*position);
        }
        drop(state);
        self.shared.work.notify_all();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Workers are not waited for: one may be blocked delivering to a
        // receiver that only goes away after this.
        self.shared.state().stopping = true;
        self.shared.work.notify_all();
    }
}

/// Room a worker uses again for every chunk. What is kept is copied out in its
/// exact size; otherwise the gaps between short and long lived data grow into
/// hundreds of megabytes while players explore.
#[derive(Default)]
struct Buffers {
    cells: Vec<State>,
    packet: Vec<u8>,
}

/// One worker: takes ready tasks until the engine stops.
fn run(shared: &Shared) {
    let mut terrain = TerrainWorker::new(&shared.terrain);
    let mut light = LightScratch::default();
    let mut packets = EncodeScratch::new(&shared.terrain.blocks, shared.biome_count);
    let mut buffers = Buffers::default();
    loop {
        let task = {
            let mut state = shared.state();
            loop {
                if state.stopping {
                    return;
                }
                if let Some(task) = state.schedule.take() {
                    break task;
                }
                state = shared
                    .work
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let (position, stage) = (task.position, task.stage);
        let made = perform(
            shared,
            &mut terrain,
            &mut light,
            &mut packets,
            &mut buffers,
            task,
        );
        let woken = shared.state().schedule.finish(position, stage, made);
        // This worker takes one of the new tasks itself.
        for _ in 1..woken {
            shared.work.notify_one();
        }
    }
}

fn perform(
    shared: &Shared,
    terrain: &mut TerrainWorker<'_>,
    light: &mut LightScratch,
    packets: &mut EncodeScratch,
    buffers: &mut Buffers,
    task: Task<Piece>,
) -> Option<Piece> {
    let (x, z) = task.position;
    match task.stage {
        Stage::Terrain => {
            let mut chunk = terrain.generate(x, z);
            let kept = without_sky(&chunk.blocks);
            terrain.take_back(std::mem::replace(&mut chunk.blocks, kept));
            Some(Piece::Terrain(Arc::new(chunk)))
        }
        Stage::Decorate => {
            let chunks: Vec<&TerrainChunk> =
                task.inputs.iter().filter_map(Piece::terrain).collect();
            let region = Region::new(&shared.terrain.blocks, chunks.try_into().ok()?);
            let decoration = shared.decorator.decorate(region, shared.seed);
            Some(Piece::Decoration(Arc::new(decoration)))
        }
        Stage::Finish => Some(Piece::Finished(Arc::new(finish(
            shared,
            x,
            z,
            &task.inputs,
            &mut buffers.cells,
        )?))),
        Stage::Send => {
            let chunks: Vec<&Arc<Finished>> =
                task.inputs.iter().filter_map(Piece::finished).collect();
            let around: [&Arc<Finished>; REGION_CHUNKS] = chunks.try_into().ok()?;
            let lit = light_shades(around.map(|chunk| &chunk.shade), light);
            let own = around[REGION_CHUNKS / 2];
            buffers.packet.clear();
            encode(
                &shared.terrain.blocks,
                x,
                z,
                &own.cells,
                &own.biomes,
                &own.signs,
                &own.shown,
                &lit,
                packets,
                &mut buffers.packet,
            );
            (shared.deliver)(Made {
                x,
                z,
                finished: Arc::clone(own),
                packet: buffers.packet.clone(),
            });
            None
        }
    }
}

fn finish(
    shared: &Shared,
    x: i32,
    z: i32,
    inputs: &[Piece],
    cells: &mut Vec<State>,
) -> Option<Finished> {
    let blocks = &shared.terrain.blocks;
    let damaged = match (shared.lookup)(x, z) {
        Lookup::Saved(saved) => {
            return Some(Finished::from_saved(blocks, saved));
        }
        Lookup::Damaged => true,
        Lookup::New => false,
    };
    let terrain = inputs.first()?.terrain()?;
    let decorations: Vec<&Decoration> = inputs.iter().filter_map(Piece::decoration).collect();
    merge(blocks, terrain, decorations.try_into().ok()?, cells);
    let biomes = terrain
        .biomes
        .iter()
        .map(|biome| shared.biome_ids[usize::from(*biome)])
        .collect();
    let shade = Shade::of(blocks, cells);
    Some(Finished {
        cells: without_sky(cells),
        biomes,
        block_ticks: Vec::new(),
        fluid_ticks: Vec::new(),
        signs: Signs::new(),
        shown: Shown::default(),
        block_entities: Arc::default(),
        damaged,
        saved: false,
        shade,
    })
}

impl Piece {
    fn terrain(&self) -> Option<&TerrainChunk> {
        match self {
            Self::Terrain(chunk) => Some(chunk),
            _ => None,
        }
    }

    fn decoration(&self) -> Option<&Decoration> {
        match self {
            Self::Decoration(decoration) => Some(decoration),
            _ => None,
        }
    }

    fn finished(&self) -> Option<&Arc<Finished>> {
        match self {
            Self::Finished(chunk) => Some(chunk),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
