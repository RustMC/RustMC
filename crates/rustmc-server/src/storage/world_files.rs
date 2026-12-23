//! A world directory on disk: chunk regions, player files, level data and
//! the edit journal, in the layout a 26.3 save uses.
//!
//! Why: one place decides where every file lives and how it is written, so
//! the game loop only says "load", "save" and "remember".
//! Done: column load and save grouped by region; the seed, clocks and
//! spawn in `level.dat`. Player files are in `players`.
//! TODO: other dimensions.
//!
//! Layout (observed in a 26.3 save, see docs/PROVENANCE.md):
//! `dimensions/minecraft/overworld/region/r.X.Z.mca` and
//! `players/data/<uuid>.dat` (gzip-compressed NBT). RustMC keeps its own
//! level data and journal under `rustmc/`, so it never overwrites a vanilla
//! save's `level.dat`. Opening a vanilla save reads its seed from
//! `data/minecraft/world_gen_settings.dat` (`data.seed`) and its age from
//! `level.dat` (`Data.Time`); its day clock is not read yet, so day time
//! starts at 0 there.

use crate::server::world::view::chunk_of_block;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use super::chunk::{ChunkError, DATA_VERSION, decode, encode};
use super::containers::{ContainerData, merge_block_entities, read_block_entities};
use super::furnaces::{FurnaceData, merge_furnace_block_entities, read_furnace_block_entities};
use super::nbt::{Tag, compound, parse_root, write_root};
use super::region_file::{REGION_SIDE, compress, read_chunk, replace_atomically, save_chunks};
use super::signs::merge_signs;
use crate::chunk_adapter::RegistryTables;
use crate::net::identity::uuid_text;
use crate::server::world::column::Column;

/// Largest player or level file accepted, so a damaged file cannot exhaust
/// memory; real ones are a few kilobytes.
const MAX_SMALL_FILE: u64 = 1024 * 1024;
/// The level name written to `level.dat`.
pub const LEVEL_NAME: &str = "RustMC world";

/// The dimension a spawn has to be in; RustMC has no other yet.
const OVERWORLD: &str = "minecraft:overworld";
/// Blocks from the origin to the edge of the world.
const WORLD_EDGE: u32 = 30_000_000;

/// Why world storage failed.
#[derive(Debug)]
pub enum StorageError {
    Io(PathBuf, io::Error),
    Chunk(PathBuf, ChunkError),
    /// A player or level file is not the expected NBT.
    Malformed(PathBuf, &'static str),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Chunk(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Malformed(path, what) => write!(f, "{}: invalid {what}", path.display()),
        }
    }
}

impl std::error::Error for StorageError {}

/// World-wide state kept in `level.dat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelData {
    pub seed: i64,
    pub world_age: u64,
    pub day_time: u64,
    /// The block the world's spawn is at, if that was saved.
    pub spawn: Option<[i32; 3]>,
}

/// A chunk read from the world's files.
#[derive(Debug)]
pub struct LoadedChunk {
    pub column: Column,
    /// What its chests, furnaces and other such blocks hold, unread.
    pub block_entities: Vec<Tag>,
}

/// The files of one world directory.
#[derive(Debug, Clone)]
pub struct WorldFiles {
    root: PathBuf,
}

pub(super) fn read_gzip_nbt(path: &Path) -> Result<Option<Tag>, StorageError> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(StorageError::Io(path.to_path_buf(), error)),
    };
    let mut bytes = Vec::new();
    GzDecoder::new(file)
        .take(MAX_SMALL_FILE)
        .read_to_end(&mut bytes)
        .map_err(|error| StorageError::Io(path.to_path_buf(), error))?;
    parse_root(&bytes)
        .map(Some)
        .map_err(|_| StorageError::Malformed(path.to_path_buf(), "NBT"))
}

pub(super) fn write_gzip_nbt(path: &Path, tag: &Tag) -> Result<(), StorageError> {
    let mut nbt = Vec::new();
    write_root(tag, &mut nbt);
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    let bytes = encoder
        .write_all(&nbt)
        .and_then(|()| encoder.finish())
        .map_err(|error| StorageError::Io(path.to_path_buf(), error))?;
    replace_atomically(path, &[&bytes]).map_err(|error| StorageError::Io(path.to_path_buf(), error))
}

/// Borrowed container and furnace maps and their loaded-chunk sets passed into
/// chunk saving.
pub struct BlockEntitySaveView<'a> {
    pub containers: &'a BTreeMap<(i32, i32, i32), ContainerData>,
    pub container_chunks: &'a HashSet<(i32, i32)>,
    pub furnaces: &'a BTreeMap<(i32, i32, i32), FurnaceData>,
    pub furnace_chunks: &'a HashSet<(i32, i32)>,
}

impl WorldFiles {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// The region file of a chunk in the Overworld's `folder`.
    fn file_in(&self, folder: &str, chunk_x: i32, chunk_z: i32) -> PathBuf {
        let side = REGION_SIDE as i32;
        self.root
            .join("dimensions/minecraft/overworld")
            .join(folder)
            .join(format!(
                "r.{}.{}.mca",
                chunk_x.div_euclid(side),
                chunk_z.div_euclid(side)
            ))
    }

    fn region_path(&self, chunk_x: i32, chunk_z: i32) -> PathBuf {
        self.file_in("region", chunk_x, chunk_z)
    }

    pub(super) fn entity_path(&self, (chunk_x, chunk_z): (i32, i32)) -> PathBuf {
        self.file_in("entities", chunk_x, chunk_z)
    }

    /// The world's folder.
    pub fn folder(&self) -> &Path {
        &self.root
    }

    /// Where the journal is kept.
    pub fn journal_directory(&self) -> PathBuf {
        self.root.join("rustmc")
    }

    pub(super) fn player_path(&self, uuid: &[u8; 16]) -> PathBuf {
        self.root
            .join("players/data")
            .join(format!("{}.dat", uuid_text(uuid)))
    }

    fn level_path(&self) -> PathBuf {
        self.root.join("rustmc").join("level.dat")
    }

    /// Seed and age of a vanilla save in this directory, if it is one.
    fn vanilla_level(&self) -> Result<Option<LevelData>, StorageError> {
        let settings_path = self.root.join("data/minecraft/world_gen_settings.dat");
        let Some(settings) = read_gzip_nbt(&settings_path)? else {
            return Ok(None);
        };
        let seed = match settings.get("data").and_then(|data| data.get("seed")) {
            Some(Tag::Long(seed)) => *seed,
            _ => return Err(StorageError::Malformed(settings_path, "data.seed")),
        };
        let level_path = self.root.join("level.dat");
        let level = read_gzip_nbt(&level_path)?;
        let data = level.as_ref().and_then(|level| level.get("Data"));
        let world_age = match data.and_then(|data| data.get("Time")) {
            Some(Tag::Long(time)) => (*time).max(0) as u64,
            _ => 0,
        };
        Ok(Some(LevelData {
            seed,
            world_age,
            day_time: 0,
            spawn: data.and_then(read_spawn),
        }))
    }

    /// Reads one saved chunk; none if it was never saved.
    pub fn load_chunk(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        tables: &RegistryTables,
    ) -> Result<Option<LoadedChunk>, StorageError> {
        let path = self.region_path(chunk_x, chunk_z);
        let side = REGION_SIDE as i32;
        let bytes = read_chunk(
            &path,
            chunk_x.rem_euclid(side) as usize,
            chunk_z.rem_euclid(side) as usize,
        )
        .map_err(|error| StorageError::Io(path.clone(), error))?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        let tag = parse_root(&bytes).map_err(|_| StorageError::Malformed(path.clone(), "chunk"))?;
        // A chunk filed under another slot is damaged: serving it would key
        // it by its own coordinates and leave the requested one missing.
        let stored = (
            tag.get("xPos").and_then(Tag::as_i32),
            tag.get("zPos").and_then(Tag::as_i32),
        );
        if stored != (Some(chunk_x), Some(chunk_z)) {
            return Err(StorageError::Malformed(path, "chunk coordinates"));
        }
        let column = decode(&tag, tables).map_err(|error| StorageError::Chunk(path, error))?;
        let mut block_entities = match tag {
            Tag::Compound(mut fields) => match fields.remove("block_entities") {
                Some(Tag::List(entities)) => entities,
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let at = |entity: &Tag, axis| entity.get(axis).and_then(Tag::as_i32);
        block_entities.retain(|entity| {
            at(entity, "x")
                .zip(at(entity, "z"))
                .is_some_and(|(x, z)| chunk_of_block((x, 0, z)) == (chunk_x, chunk_z))
        });
        Ok(Some(LoadedChunk {
            column,
            block_entities,
        }))
    }

    /// The blocks of a saved chunk, for those who need nothing else of it.
    pub fn load_column(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        tables: &RegistryTables,
    ) -> Result<Option<Column>, StorageError> {
        let chunk = self.load_chunk(chunk_x, chunk_z, tables)?;
        Ok(chunk.map(|chunk| chunk.column))
    }

    /// Reads chest and barrel block entities saved in chunk `(chunk_x, chunk_z)`.
    pub fn load_chunk_containers(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        max_stack: impl Fn(&str) -> Option<u16>,
    ) -> Result<BTreeMap<(i32, i32, i32), ContainerData>, StorageError> {
        self.chunk_block_entities(chunk_x, chunk_z, |tag| read_block_entities(tag, max_stack))
    }

    /// Reads furnace, smoker, and blast furnace block entities saved in chunk
    /// `(chunk_x, chunk_z)`.
    pub fn load_chunk_furnaces(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        max_stack: impl Fn(&str) -> Option<u16>,
    ) -> Result<BTreeMap<(i32, i32, i32), FurnaceData>, StorageError> {
        self.chunk_block_entities(chunk_x, chunk_z, |tag| {
            read_furnace_block_entities(tag, max_stack)
        })
    }

    /// The block entities `read` finds in chunk `(chunk_x, chunk_z)`, keeping
    /// only those whose position lies in that chunk.
    fn chunk_block_entities<T>(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        read: impl FnOnce(&Tag) -> BTreeMap<(i32, i32, i32), T>,
    ) -> Result<BTreeMap<(i32, i32, i32), T>, StorageError> {
        let path = self.region_path(chunk_x, chunk_z);
        let side = REGION_SIDE as i32;
        let bytes = read_chunk(
            &path,
            chunk_x.rem_euclid(side) as usize,
            chunk_z.rem_euclid(side) as usize,
        )
        .map_err(|error| StorageError::Io(path.clone(), error))?;
        let Some(bytes) = bytes else {
            return Ok(BTreeMap::new());
        };
        let tag = parse_root(&bytes).map_err(|_| StorageError::Malformed(path, "chunk"))?;
        let mut found = read(&tag);
        found.retain(|pos, _| chunk_of_block(*pos) == (chunk_x, chunk_z));
        Ok(found)
    }

    /// Saves columns, one atomic rewrite per region file touched.
    pub fn save_columns<'a>(
        &self,
        columns: impl IntoIterator<Item = &'a Column>,
        tables: &RegistryTables,
        game_time: u64,
        timestamp: u32,
    ) -> Result<usize, StorageError> {
        self.save_columns_with_block_entities(columns, tables, game_time, timestamp, None)
    }

    /// Saves columns while updating chest/barrel and furnace `block_entities`
    /// for tracked chunks.
    pub fn save_columns_with_block_entities<'a>(
        &self,
        columns: impl IntoIterator<Item = &'a Column>,
        tables: &RegistryTables,
        game_time: u64,
        timestamp: u32,
        entities: Option<BlockEntitySaveView<'_>>,
    ) -> Result<usize, StorageError> {
        let mut regions: BTreeMap<PathBuf, BTreeMap<(usize, usize), _>> = BTreeMap::new();
        let side = REGION_SIDE as i32;
        let mut count = 0;
        for column in columns {
            let path = self.region_path(column.x, column.z);
            let Tag::Compound(modelled) = encode(column, tables, game_time as i64)
                .map_err(|error| StorageError::Chunk(path.clone(), error))?
            else {
                return Err(StorageError::Malformed(path, "chunk"));
            };
            let mut merged =
                merge_chunk(self.stored_chunk_tags(&path, column.x, column.z)?, modelled);
            // Before the containers, which write their own entries anew.
            column.shown().drop_replaced(&mut merged);
            merge_signs(&mut merged, column.signs());
            if let Some(ref view) = entities {
                if view.container_chunks.contains(&(column.x, column.z)) {
                    merge_block_entities(&mut merged, column.x, column.z, view.containers);
                }
                if view.furnace_chunks.contains(&(column.x, column.z)) {
                    merge_furnace_block_entities(&mut merged, column.x, column.z, view.furnaces);
                }
            }
            let tag = Tag::Compound(merged);
            let mut nbt = Vec::new();
            write_root(&tag, &mut nbt);
            let stored = compress(&nbt).map_err(|error| StorageError::Io(path.clone(), error))?;
            regions.entry(path).or_default().insert(
                (
                    column.x.rem_euclid(side) as usize,
                    column.z.rem_euclid(side) as usize,
                ),
                stored,
            );
            count += 1;
        }
        // One region that cannot be written does not stop the others.
        let mut failed = None;
        for (path, chunks) in regions {
            if let Err(error) = save_chunks(&path, chunks, timestamp) {
                failed.get_or_insert(StorageError::Io(path, error));
            }
        }
        failed.map_or(Ok(count), Err)
    }

    /// The tags of the chunk already saved in a slot, or none.
    fn stored_chunk_tags(
        &self,
        path: &Path,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Result<BTreeMap<String, Tag>, StorageError> {
        let side = REGION_SIDE as i32;
        let bytes = read_chunk(
            path,
            chunk_x.rem_euclid(side) as usize,
            chunk_z.rem_euclid(side) as usize,
        )
        .map_err(|error| StorageError::Io(path.to_path_buf(), error))?;
        let Some(bytes) = bytes else {
            return Ok(BTreeMap::new());
        };
        match parse_root(&bytes) {
            Ok(Tag::Compound(tags)) => Ok(tags),
            _ => Err(StorageError::Malformed(path.to_path_buf(), "chunk")),
        }
    }

    /// The world's saved seed and clocks: RustMC's own level data, else a
    /// vanilla save's, else `None` for a new world.
    pub fn load_level(&self) -> Result<Option<LevelData>, StorageError> {
        let path = self.level_path();
        let Some(tag) = read_gzip_nbt(&path)? else {
            return self.vanilla_level();
        };
        let data = tag
            .get("Data")
            .ok_or_else(|| StorageError::Malformed(path.clone(), "Data"))?;
        let long = |key: &'static str| match data.get(key) {
            Some(Tag::Long(value)) => Ok(*value),
            _ => Err(StorageError::Malformed(path.clone(), key)),
        };
        Ok(Some(LevelData {
            seed: long("RustMCSeed")?,
            world_age: long("Time")?.max(0) as u64,
            day_time: long("DayTime")?.max(0) as u64,
            spawn: read_spawn(data),
        }))
    }

    /// Saves the seed, clocks and spawn.
    pub fn save_level(&self, level: &LevelData) -> Result<(), StorageError> {
        let mut data = vec![
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("LevelName", Tag::String(LEVEL_NAME.to_owned())),
            ("Time", Tag::Long(level.world_age as i64)),
            ("DayTime", Tag::Long(level.day_time as i64)),
            ("RustMCSeed", Tag::Long(level.seed)),
        ];
        if let Some(at) = level.spawn {
            data.push(("spawn", spawn_tag(at)));
        }
        let level = compound(&[("Data", compound(&data))]);
        write_gzip_nbt(&self.level_path(), &level)
    }
}

/// `spawn` of the level data, as the official server writes it.
fn spawn_tag(at: [i32; 3]) -> Tag {
    compound(&[
        ("pos", Tag::IntArray(at.to_vec())),
        ("dimension", Tag::String(OVERWORLD.to_owned())),
        ("yaw", Tag::Float(0.0)),
        ("pitch", Tag::Float(0.0)),
    ])
}

/// The spawn block in level data, if it is one in the Overworld that a
/// player can stand at.
fn read_spawn(data: &Tag) -> Option<[i32; 3]> {
    let spawn = data.get("spawn")?;
    let Some(Tag::IntArray(at)) = spawn.get("pos") else {
        return None;
    };
    let at: [i32; 3] = at.as_slice().try_into().ok()?;
    let inside = |value: i32| value.unsigned_abs() < WORLD_EDGE;
    let overworld = matches!(spawn.get("dimension"), Some(Tag::String(name)) if name == OVERWORLD);
    (overworld && inside(at[0]) && inside(at[2]) && (-64..=320).contains(&at[1])).then_some(at)
}

#[cfg(test)]
mod tests;

/// The chunk to write: the saved chunk's tags with RustMC's modelled ones
/// replacing theirs. Block entities, ticks, structures and other tags RustMC
/// does not model survive a rewrite; `Heightmaps` is dropped so vanilla
/// recomputes it from the new blocks, and a saved `InhabitedTime` is kept.
fn merge_chunk(
    mut stored: BTreeMap<String, Tag>,
    mut modelled: BTreeMap<String, Tag>,
) -> BTreeMap<String, Tag> {
    stored.remove("Heightmaps");
    if stored.contains_key("InhabitedTime") {
        modelled.remove("InhabitedTime");
    }
    stored.extend(modelled);
    stored
}
