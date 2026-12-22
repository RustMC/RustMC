//! Entity files: the items on the ground of a chunk.
//!
//! Why: what players drop has to be there after a restart, and a world has to
//! open on the official server with the same items lying in it.
//! Done: reading and writing items in `entities/r.X.Z.mca` with all their
//! tags; every other entity in such a file, and an item RustMC cannot read, is
//! written back unchanged.
//! TODO: animals and monsters, experience orbs, arrows and falling blocks, which
//! are not kept in these files yet (#240).
//!
//! Sources: the files the official 26.3 server wrote for thrown, summoned and
//! unmoving items (docs/provenance/saved-files.md).

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::chunk::DATA_VERSION;
use super::items::{read_stack, stack_tag};
use super::nbt::{Tag, compound, parse_root, write_root};
use super::players::MAX_SAVED_COORDINATE;
use super::region_file::REGION_SIDE;
use super::region_file::{compress, read_chunk, save_chunks};
use super::world_files::{StorageError, WorldFiles};
use crate::item::ItemStack;

const ITEM: &str = "minecraft:item";
/// Blocks per tick no item reaches. More is damage in the file and would
/// carry the item out of the world.
const FASTEST: f64 = 10.0;

/// The tag with the health of an entity.
const HEALTH: &str = "Health";
/// Health of an item that appears.
const ITEM_HEALTH: i16 = 5;

/// Tags of a new item as the official server writes them. RustMC uses only its
/// health.
fn new_item_tags() -> BTreeMap<String, Tag> {
    let tags = [
        (HEALTH, Tag::Short(ITEM_HEALTH)),
        ("Invulnerable", Tag::Byte(0)),
        ("fall_distance", Tag::Double(0.0)),
        ("Air", Tag::Short(300)),
        ("PortalCooldown", Tag::Int(0)),
        ("Rotation", Tag::List(vec![Tag::Float(0.0); 2])),
        ("Fire", Tag::Short(0)),
    ];
    tags.map(|(name, tag)| (name.to_owned(), tag)).into()
}

/// Whether an entity is an item on the ground.
pub fn is_item(entity: &Tag) -> bool {
    entity.get("id").and_then(Tag::as_str) == Some(ITEM)
}

/// An item on the ground as its file has it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundItem {
    pub uuid: [u8; 16],
    pub stack: ItemStack,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub on_ground: bool,
    /// Ticks it has been there; an item that never despawns has -32,768.
    pub age: i16,
    /// Ticks until it can be picked up; 32,767 means never.
    pub pickup_delay: i16,
    /// Its other tags, written back unchanged.
    pub other: BTreeMap<String, Tag>,
}

impl GroundItem {
    /// An item that appears now.
    pub fn new(
        uuid: [u8; 16],
        stack: ItemStack,
        position: [f64; 3],
        velocity: [f64; 3],
        pickup_delay: i16,
    ) -> Self {
        Self {
            uuid,
            stack,
            position,
            velocity,
            on_ground: false,
            age: 0,
            pickup_delay,
            other: new_item_tags(),
        }
    }

    /// Takes `damage` from its health. Returns whether anything is left of it.
    pub fn hurt(&mut self, damage: f32) -> bool {
        let health = match self.other.get(HEALTH) {
            Some(Tag::Short(health)) => *health,
            _ => ITEM_HEALTH,
        };
        // Health is a whole number, and what is left of a point is lost.
        let left = (f32::from(health) - damage) as i16;
        self.other.insert(HEALTH.to_owned(), Tag::Short(left));
        left > 0
    }

    /// The entity as it stands in a file.
    pub fn tag(&self) -> Tag {
        let vector = |values: [f64; 3]| Tag::List(values.map(Tag::Double).to_vec());
        let uuid = self.uuid.as_chunks::<4>().0;
        let mut tags = self.other.clone();
        tags.extend(
            [
                ("id", Tag::String(ITEM.to_owned())),
                (
                    "UUID",
                    Tag::IntArray(uuid.iter().map(|part| i32::from_be_bytes(*part)).collect()),
                ),
                ("Item", stack_tag(&self.stack)),
                ("Pos", vector(self.position)),
                ("Motion", vector(self.velocity)),
                ("OnGround", Tag::Byte(i8::from(self.on_ground))),
                ("Age", Tag::Short(self.age)),
                ("PickupDelay", Tag::Short(self.pickup_delay)),
            ]
            .map(|(name, tag)| (name.to_owned(), tag)),
        );
        Tag::Compound(tags)
    }

    /// Reads an entity, if it is an item RustMC can read in `chunk`.
    pub fn read(
        tag: &Tag,
        chunk: (i32, i32),
        max_stack: impl Fn(&str) -> Option<u16>,
    ) -> Option<Self> {
        let Tag::Compound(tags) = tag else {
            return None;
        };
        if !is_item(tag) {
            return None;
        }
        let vector = |name| -> Option<[f64; 3]> {
            let values = tag.get(name)?.as_list()?.iter().map(|value| match value {
                Tag::Double(value) if value.is_finite() => Some(*value),
                _ => None,
            });
            values.collect::<Option<Vec<_>>>()?.try_into().ok()
        };
        let short = |name| match tag.get(name) {
            Some(Tag::Short(value)) => Some(*value),
            None => Some(0),
            Some(_) => None,
        };
        let Some(Tag::IntArray(parts)) = tag.get("UUID") else {
            return None;
        };
        let parts: [i32; 4] = parts.as_slice().try_into().ok()?;
        let position = vector("Pos")?;
        let inside = position.iter().all(|at| at.abs() <= MAX_SAVED_COORDINATE)
            && chunk_of(position) == chunk;
        if !inside {
            return None;
        }
        let item = Self {
            uuid: parts.map(i32::to_be_bytes).as_flattened().try_into().ok()?,
            stack: read_stack(tag.get("Item")?, max_stack).ok()?,
            position,
            velocity: vector("Motion")?
                .map(|speed| if speed.abs() <= FASTEST { speed } else { 0.0 }),
            on_ground: tag.get("OnGround").and_then(Tag::as_i32) == Some(1),
            age: short("Age")?,
            pickup_delay: short("PickupDelay")?,
            other: tags.clone(),
        };
        Some(item)
    }
}

/// The chunk an entity at `position` is in.
fn chunk_of(position: [f64; 3]) -> (i32, i32) {
    crate::server::world::view::chunk_of(position[0], position[2])
}

/// Where in its region a chunk is.
fn local((x, z): (i32, i32)) -> (usize, usize) {
    let side = REGION_SIDE as i32;
    (x.rem_euclid(side) as usize, z.rem_euclid(side) as usize)
}

impl WorldFiles {
    /// The entities saved for a chunk; none if it has no entry.
    pub fn load_entities(&self, chunk: (i32, i32)) -> Result<Option<Vec<Tag>>, StorageError> {
        let path = self.entity_path(chunk);
        let (x, z) = local(chunk);
        let malformed = || StorageError::Malformed(path.clone(), "entities");
        let bytes = match read_chunk(&path, x, z) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(None),
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                return Err(malformed());
            }
            Err(error) => return Err(StorageError::Io(path, error)),
        };
        let Ok(Tag::Compound(mut root)) = parse_root(&bytes) else {
            return Err(malformed());
        };
        let position = Tag::IntArray(vec![chunk.0, chunk.1]);
        match root.remove("Entities") {
            Some(Tag::List(entities)) if root.get("Position") == Some(&position) => {
                Ok(Some(entities))
            }
            _ => Err(malformed()),
        }
    }

    /// Writes the items of chunks into the entity files, in the place of
    /// those the files have. `is_readable` says which saved entities they
    /// replace; the others stay.
    pub fn save_ground_items(
        &self,
        chunks: BTreeMap<(i32, i32), Vec<Tag>>,
        is_readable: impl Fn(&Tag, (i32, i32)) -> bool,
        timestamp: u32,
    ) -> Result<(), StorageError> {
        let mut regions: BTreeMap<PathBuf, BTreeMap<(usize, usize), _>> = BTreeMap::new();
        for (chunk, items) in chunks {
            let path = self.entity_path(chunk);
            let stored = match self.load_entities(chunk) {
                Ok(stored) => stored,
                // Nothing in it can be read, so nothing is lost with it.
                Err(StorageError::Malformed(..)) => Some(Vec::new()),
                Err(error) => return Err(error),
            };
            if stored.is_none() && items.is_empty() {
                continue;
            }
            let mut entities = stored.unwrap_or_default();
            entities.retain(|entity| !is_readable(entity, chunk));
            entities.extend(items);
            let root = compound(&[
                ("DataVersion", Tag::Int(DATA_VERSION)),
                ("Position", Tag::IntArray(vec![chunk.0, chunk.1])),
                ("Entities", Tag::List(entities)),
            ]);
            let mut nbt = Vec::new();
            write_root(&root, &mut nbt);
            let packed = compress(&nbt).map_err(|error| StorageError::Io(path.clone(), error))?;
            regions
                .entry(path)
                .or_default()
                .insert(local(chunk), packed);
        }
        for (path, chunks) in regions {
            save_chunks(&path, chunks, timestamp).map_err(|error| StorageError::Io(path, error))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
