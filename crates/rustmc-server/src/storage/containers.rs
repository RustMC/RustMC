//! Chest and barrel block entities in the official 26.3 chunk NBT format.
//!
//! Why: container contents live in each chunk's `block_entities` list so worlds
//! move cleanly between RustMC and the official server without losing items.
//! Done: reading and writing `minecraft:chest`, `minecraft:trapped_chest` and
//! `minecraft:barrel` `block_entities` (`id`, `x`, `y`, `z`, `keepPacked`,
//! `Items`), preserving unread item stacks via `KeptStack`, preserving extra
//! tags on container block entities, and preserving all other block entities
//! when saving a chunk.
//! TODO: loot tables (`LootTable`) rolled on first open; custom lock items.
//!
//! Sources: Anvil chunk files saved by the official Java 26.3 server
//! (docs/PROVENANCE.md, chests and barrels); minecraft.wiki `Chunk format` and
//! `Chest`.

use std::collections::BTreeMap;

use super::items::{read_stack, stack_tag};
use super::nbt::Tag;
use super::players::{KeptStack, is_reserved};
use crate::item::ItemStack;

/// Number of inventory slots in one chest block or barrel.
pub const CONTAINER_SLOTS: usize = 27;

/// Block entity types of the containers RustMC models, from the 26.3
/// `minecraft:block_entity_type` registry. Each is also the name of a block;
/// every other chest block, such as the copper chests, saves as `chest`.
const CONTAINER_ENTITY_IDS: [&str; 3] = [
    "minecraft:chest",
    "minecraft:trapped_chest",
    "minecraft:barrel",
];
/// The block entity type of chest blocks without one of their own.
const CHEST_ENTITY_ID: &str = "minecraft:chest";

/// Container block entity ids modelled by RustMC.
pub fn is_container_entity_id(id: &str) -> bool {
    CONTAINER_ENTITY_IDS.contains(&id)
}

/// The chunk `block_entities` `id` saved for container block `base`.
pub fn entity_id_for_block(base: &str) -> &'static str {
    CONTAINER_ENTITY_IDS
        .into_iter()
        .find(|id| *id == base)
        .unwrap_or(CHEST_ENTITY_ID)
}

/// Contents and preserved tags of one 27-slot container block entity.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerData {
    /// Block entity type id (`minecraft:chest`, `minecraft:trapped_chest`, or
    /// `minecraft:barrel`).
    pub id: String,
    /// Readable stacks indexed by slot `0..27`.
    pub slots: [Option<ItemStack>; CONTAINER_SLOTS],
    /// Stored stacks RustMC cannot read, written back unchanged when their
    /// slot remains empty.
    pub kept: Vec<KeptStack>,
    /// Extra NBT tags on this block entity (such as `CustomName` or
    /// `components`), written back unchanged.
    pub extra: BTreeMap<String, Tag>,
}

impl ContainerData {
    /// An empty container of block entity type `id`.
    pub fn empty(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            slots: std::array::from_fn(|_| None),
            kept: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Whether an unreadable stack is in `slot`, which looks empty.
    pub fn is_reserved(&self, slot: usize) -> bool {
        is_reserved(&self.kept, slot)
    }
}

/// Reads one container block entity compound if its `id` is a chest or barrel.
pub fn read_container_entity(
    tag: &Tag,
    max_stack: impl Fn(&str) -> Option<u16>,
) -> Option<((i32, i32, i32), ContainerData)> {
    let Tag::Compound(fields) = tag else {
        return None;
    };
    let id = fields.get("id").and_then(Tag::as_str)?;
    if !is_container_entity_id(id) {
        return None;
    }
    let x = fields.get("x").and_then(Tag::as_i32)?;
    let y = fields.get("y").and_then(Tag::as_i32)?;
    let z = fields.get("z").and_then(Tag::as_i32)?;
    let mut data = ContainerData::empty(id);
    if let Some(items) = fields.get("Items").and_then(Tag::as_list) {
        for item in items {
            let slot = match item.get("Slot") {
                Some(Tag::Byte(slot)) => usize::try_from(*slot).ok(),
                _ => None,
            };
            let Some(slot) = slot.filter(|s| *s < CONTAINER_SLOTS) else {
                continue;
            };
            match read_stack(item, &max_stack) {
                Ok(stack) => data.slots[slot] = Some(stack),
                Err(_) => data.kept.push(KeptStack {
                    slot: slot as u8,
                    tag: item.clone(),
                }),
            }
        }
    }
    for (key, value) in fields {
        if !matches!(
            key.as_str(),
            "id" | "x" | "y" | "z" | "keepPacked" | "Items"
        ) {
            data.extra.insert(key.clone(), value.clone());
        }
    }
    Some(((x, y, z), data))
}

/// Reads every chest and barrel block entity from a chunk root compound.
pub fn read_block_entities(
    chunk_tag: &Tag,
    max_stack: impl Fn(&str) -> Option<u16>,
) -> BTreeMap<(i32, i32, i32), ContainerData> {
    let mut out = BTreeMap::new();
    let Some(list) = chunk_tag.get("block_entities").and_then(Tag::as_list) else {
        return out;
    };
    for entry in list {
        if let Some((pos, data)) = read_container_entity(entry, &max_stack) {
            out.insert(pos, data);
        }
    }
    out
}

/// Encodes one container block entity as a chunk `block_entities` compound.
pub fn container_tag((x, y, z): (i32, i32, i32), data: &ContainerData) -> Tag {
    let mut fields = data.extra.clone();
    fields.insert("id".to_owned(), Tag::String(data.id.clone()));
    fields.insert("x".to_owned(), Tag::Int(x));
    fields.insert("y".to_owned(), Tag::Int(y));
    fields.insert("z".to_owned(), Tag::Int(z));
    fields.insert("keepPacked".to_owned(), Tag::Byte(0));
    let mut items = Vec::new();
    for (slot, stack) in data.slots.iter().enumerate() {
        if let Some(stack) = stack
            && let Tag::Compound(mut entry) = stack_tag(stack)
        {
            entry.insert("Slot".to_owned(), Tag::Byte(slot as i8));
            items.push(Tag::Compound(entry));
        }
    }
    for kept in &data.kept {
        let index = usize::from(kept.slot);
        if index < CONTAINER_SLOTS && data.slots[index].is_none() {
            items.push(kept.tag.clone());
        }
    }
    fields.insert("Items".to_owned(), Tag::List(items));
    Tag::Compound(fields)
}

/// Updates `stored["block_entities"]` for chunk `(chunk_x, chunk_z)`,
/// replacing container entries with `containers` while preserving all other
/// block entities untouched.
pub fn merge_block_entities(
    stored: &mut BTreeMap<String, Tag>,
    chunk_x: i32,
    chunk_z: i32,
    containers: &BTreeMap<(i32, i32, i32), ContainerData>,
) {
    let had_field = stored.contains_key("block_entities");
    let mut kept_entities = Vec::new();
    if let Some(Tag::List(existing)) = stored.remove("block_entities") {
        for entry in existing {
            let is_container = entry
                .get("id")
                .and_then(Tag::as_str)
                .is_some_and(is_container_entity_id);
            if !is_container {
                kept_entities.push(entry);
            }
        }
    }
    for (&pos, data) in containers {
        if pos.0.div_euclid(16) == chunk_x && pos.2.div_euclid(16) == chunk_z {
            kept_entities.push(container_tag(pos, data));
        }
    }
    if !kept_entities.is_empty() || had_field {
        stored.insert("block_entities".to_owned(), Tag::List(kept_entities));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::nbt::compound;

    fn max_stack(item: &str) -> Option<u16> {
        match item {
            "minecraft:stone" | "minecraft:dirt" => Some(64),
            "minecraft:diamond_sword" => Some(1),
            _ => None,
        }
    }

    #[test]
    fn round_trips_readable_kept_and_extra_tags() {
        let unread_item = compound(&[
            ("Slot", Tag::Byte(26)),
            ("id", Tag::String("minecraft:diamond_sword".to_owned())),
            ("count", Tag::Int(1)),
            (
                "components",
                compound(&[("minecraft:custom_data", compound(&[("foo", Tag::Int(1))]))]),
            ),
        ]);
        let chest = compound(&[
            ("id", Tag::String("minecraft:chest".to_owned())),
            ("x", Tag::Int(2)),
            ("y", Tag::Int(-60)),
            ("z", Tag::Int(10)),
            ("keepPacked", Tag::Byte(0)),
            ("CustomName", Tag::String("Loot".to_owned())),
            (
                "Items",
                Tag::List(vec![
                    compound(&[
                        ("Slot", Tag::Byte(0)),
                        ("id", Tag::String("minecraft:stone".to_owned())),
                        ("count", Tag::Int(5)),
                    ]),
                    unread_item.clone(),
                ]),
            ),
        ]);
        let chunk = compound(&[("block_entities", Tag::List(vec![chest]))]);
        let loaded = read_block_entities(&chunk, max_stack);
        let data = loaded.get(&(2, -60, 10)).expect("chest loaded");
        assert_eq!(
            data.slots[0].as_ref().map(|s| (s.item(), s.count())),
            Some(("minecraft:stone", 5))
        );
        assert!(data.slots[26].is_none());
        assert_eq!(data.kept.len(), 1);
        assert_eq!(data.kept[0].slot, 26);

        let saved = container_tag((2, -60, 10), data);
        assert_eq!(saved.get("CustomName").and_then(Tag::as_str), Some("Loot"));
        let items = saved.get("Items").and_then(Tag::as_list).expect("Items");
        assert_eq!(items.len(), 2);
        assert!(items.contains(&unread_item));
    }

    #[test]
    fn merge_keeps_other_block_entities_and_drops_removed_chests() {
        let sign = compound(&[
            ("id", Tag::String("minecraft:sign".to_owned())),
            ("x", Tag::Int(1)),
            ("y", Tag::Int(64)),
            ("z", Tag::Int(1)),
        ]);
        let old_chest = compound(&[
            ("id", Tag::String("minecraft:chest".to_owned())),
            ("x", Tag::Int(2)),
            ("y", Tag::Int(64)),
            ("z", Tag::Int(2)),
            ("Items", Tag::List(vec![])),
        ]);
        let mut stored = BTreeMap::from([(
            "block_entities".to_owned(),
            Tag::List(vec![sign.clone(), old_chest]),
        )]);
        let mut barrel = ContainerData::empty("minecraft:barrel");
        barrel.slots[3] = Some(ItemStack::try_new("minecraft:dirt", 12, 64).expect("dirt"));
        let containers = BTreeMap::from([((3, 64, 3), barrel)]);
        merge_block_entities(&mut stored, 0, 0, &containers);
        let list = stored
            .get("block_entities")
            .and_then(Tag::as_list)
            .expect("list");
        assert_eq!(list.len(), 2);
        assert!(list.contains(&sign));
        assert!(
            list.iter()
                .any(|e| e.get("id").and_then(Tag::as_str) == Some("minecraft:barrel"))
        );
    }
}
