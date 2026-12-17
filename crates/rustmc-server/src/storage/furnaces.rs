//! Furnace, smoker, and blast furnace block entities in the official 26.3
//! chunk NBT format.
//!
//! Why: furnaces keep smelting across saves, restarts, and transfers between
//! RustMC and the official server, so their slots, burn/cook timers, speed
//! multiplier, and recipe counts use the exact 26.3 `block_entities` schema.
//! Done: reading and writing `minecraft:furnace`, `minecraft:smoker`, and
//! `minecraft:blast_furnace` (`Items`, `lit_time_remaining`, `lit_total_time`,
//! `cooking_time_spent`, `cooking_total_time`, `speed_multiplier`,
//! `RecipesUsed`), preserving unread item stacks via `KeptStack`, preserving
//! extra tags on furnace block entities, and preserving all other block
//! entities when saving a chunk.
//! Not done: awarding stored `RecipesUsed` experience when taking output
//! (tracked for later).
//!
//! Sources: Anvil chunk files and `data get block` output from the official
//! Java 26.3 server (`docs/PROVENANCE.md`, furnaces); minecraft.wiki `Furnace`.

use std::collections::BTreeMap;

use super::items::{read_stack, stack_tag};
use super::nbt::Tag;
use super::players::KeptStack;
use crate::item::ItemStack;
use crate::recipes::FurnaceKind;

/// Number of inventory slots in a furnace, smoker, or blast furnace
/// (`0` input, `1` fuel, `2` output).
pub const FURNACE_SLOTS: usize = 3;

/// Maps a block entity `id` to its [`FurnaceKind`].
pub fn furnace_kind_from_id(id: &str) -> Option<FurnaceKind> {
    match id {
        "minecraft:furnace" => Some(FurnaceKind::Furnace),
        "minecraft:smoker" => Some(FurnaceKind::Smoking),
        "minecraft:blast_furnace" => Some(FurnaceKind::Blasting),
        _ => None,
    }
}

/// Official 26.3 block entity `id` for `kind`.
pub const fn furnace_entity_id(kind: FurnaceKind) -> &'static str {
    match kind {
        FurnaceKind::Furnace => "minecraft:furnace",
        FurnaceKind::Smoking => "minecraft:smoker",
        FurnaceKind::Blasting => "minecraft:blast_furnace",
    }
}

/// Whether `id` is a furnace, smoker, or blast furnace block entity.
pub fn is_furnace_entity_id(id: &str) -> bool {
    furnace_kind_from_id(id).is_some()
}

/// Persistent state of one furnace, smoker, or blast furnace block entity.
#[derive(Debug, Clone, PartialEq)]
pub struct FurnaceData {
    pub kind: FurnaceKind,
    /// `0` input, `1` fuel, `2` output.
    pub slots: [Option<ItemStack>; FURNACE_SLOTS],
    pub lit_time_remaining: u16,
    pub lit_total_time: u16,
    pub cooking_time_spent: u16,
    pub cooking_total_time: u16,
    /// Recipe id -> count smelted (official `RecipesUsed` map).
    pub recipes_used: BTreeMap<String, i32>,
    /// Unreadable item stacks kept untouched until their slot is filled.
    pub kept: Vec<KeptStack>,
    /// Unknown NBT tags on this block entity preserved unchanged.
    pub extra: BTreeMap<String, Tag>,
}

impl FurnaceData {
    pub fn empty(kind: FurnaceKind) -> Self {
        Self {
            kind,
            slots: [None, None, None],
            lit_time_remaining: 0,
            lit_total_time: 0,
            cooking_time_spent: 0,
            cooking_total_time: 0,
            recipes_used: BTreeMap::new(),
            kept: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    /// Whether the furnace has any non-zero timer, stored item, or recipe count
    /// that requires keeping it in memory/disk.
    pub fn is_empty(&self) -> bool {
        self.lit_time_remaining == 0
            && self.cooking_time_spent == 0
            && self.slots.iter().all(Option::is_none)
            && self.recipes_used.is_empty()
            && self.kept.is_empty()
            && self.extra.is_empty()
    }
}

fn read_u16_tag(tag: Option<&Tag>) -> u16 {
    match tag {
        Some(Tag::Int(v)) => u16::try_from((*v).max(0)).unwrap_or(u16::MAX),
        Some(Tag::Short(v)) => u16::try_from((*v).max(0)).unwrap_or(u16::MAX),
        _ => 0,
    }
}

/// Reads one furnace/smoker/blast-furnace block entity compound.
pub fn read_furnace_entity(
    tag: &Tag,
    max_stack: impl Fn(&str) -> Option<u16>,
) -> Option<((i32, i32, i32), FurnaceData)> {
    let Tag::Compound(fields) = tag else {
        return None;
    };
    let id = fields.get("id").and_then(Tag::as_str)?;
    let kind = furnace_kind_from_id(id)?;
    let x = fields.get("x").and_then(Tag::as_i32)?;
    let y = fields.get("y").and_then(Tag::as_i32)?;
    let z = fields.get("z").and_then(Tag::as_i32)?;
    let mut data = FurnaceData::empty(kind);
    data.lit_time_remaining = read_u16_tag(fields.get("lit_time_remaining"));
    data.lit_total_time = read_u16_tag(fields.get("lit_total_time"));
    data.cooking_time_spent = read_u16_tag(fields.get("cooking_time_spent"));
    data.cooking_total_time = read_u16_tag(fields.get("cooking_total_time"));
    if let Some(items) = fields.get("Items").and_then(Tag::as_list) {
        for item in items {
            let slot = match item.get("Slot") {
                Some(Tag::Byte(s)) => usize::try_from(*s).ok(),
                _ => None,
            };
            let Some(slot) = slot.filter(|s| *s < FURNACE_SLOTS) else {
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
    if let Some(Tag::Compound(used)) = fields.get("RecipesUsed") {
        for (recipe, val) in used {
            if let Some(count) = val.as_i32()
                && count > 0
            {
                data.recipes_used.insert(recipe.clone(), count);
            }
        }
    }
    for (key, value) in fields {
        if !matches!(
            key.as_str(),
            "id" | "x"
                | "y"
                | "z"
                | "keepPacked"
                | "Items"
                | "lit_time_remaining"
                | "lit_total_time"
                | "cooking_time_spent"
                | "cooking_total_time"
                | "speed_multiplier"
                | "RecipesUsed"
        ) {
            data.extra.insert(key.clone(), value.clone());
        }
    }
    Some(((x, y, z), data))
}

/// Reads every furnace, smoker, and blast furnace block entity from a chunk.
pub fn read_furnace_block_entities(
    chunk_tag: &Tag,
    max_stack: impl Fn(&str) -> Option<u16>,
) -> BTreeMap<(i32, i32, i32), FurnaceData> {
    let mut out = BTreeMap::new();
    let Some(list) = chunk_tag.get("block_entities").and_then(Tag::as_list) else {
        return out;
    };
    for entry in list {
        if let Some((pos, data)) = read_furnace_entity(entry, &max_stack) {
            out.insert(pos, data);
        }
    }
    out
}

/// Encodes one furnace block entity as a 26.3 chunk `block_entities` compound.
pub fn furnace_tag((x, y, z): (i32, i32, i32), data: &FurnaceData) -> Tag {
    let mut fields = data.extra.clone();
    fields.insert(
        "id".to_owned(),
        Tag::String(furnace_entity_id(data.kind).to_owned()),
    );
    fields.insert("x".to_owned(), Tag::Int(x));
    fields.insert("y".to_owned(), Tag::Int(y));
    fields.insert("z".to_owned(), Tag::Int(z));
    fields.insert("keepPacked".to_owned(), Tag::Byte(0));
    fields.insert(
        "lit_time_remaining".to_owned(),
        Tag::Int(i32::from(data.lit_time_remaining)),
    );
    fields.insert(
        "lit_total_time".to_owned(),
        Tag::Int(i32::from(data.lit_total_time)),
    );
    fields.insert(
        "cooking_time_spent".to_owned(),
        Tag::Int(i32::from(data.cooking_time_spent)),
    );
    fields.insert(
        "cooking_total_time".to_owned(),
        Tag::Int(i32::from(data.cooking_total_time)),
    );
    fields.insert(
        "speed_multiplier".to_owned(),
        Tag::Float(f32::from(data.kind.speed_divisor())),
    );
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
        if index < FURNACE_SLOTS && data.slots[index].is_none() {
            items.push(kept.tag.clone());
        }
    }
    fields.insert("Items".to_owned(), Tag::List(items));
    if !data.recipes_used.is_empty() {
        let used = data
            .recipes_used
            .iter()
            .map(|(k, &v)| (k.clone(), Tag::Int(v)))
            .collect();
        fields.insert("RecipesUsed".to_owned(), Tag::Compound(used));
    }
    Tag::Compound(fields)
}

/// Replaces furnace/smoker/blast-furnace entries in `stored["block_entities"]`
/// for chunk `(chunk_x, chunk_z)`, preserving all other block entities.
pub fn merge_furnace_block_entities(
    stored: &mut BTreeMap<String, Tag>,
    chunk_x: i32,
    chunk_z: i32,
    furnaces: &BTreeMap<(i32, i32, i32), FurnaceData>,
) {
    let had_field = stored.contains_key("block_entities");
    let mut kept_entities = Vec::new();
    if let Some(Tag::List(existing)) = stored.remove("block_entities") {
        for entry in existing {
            let is_furnace = entry
                .get("id")
                .and_then(Tag::as_str)
                .is_some_and(is_furnace_entity_id);
            if !is_furnace {
                kept_entities.push(entry);
            }
        }
    }
    for (&pos, data) in furnaces {
        if pos.0.div_euclid(16) == chunk_x && pos.2.div_euclid(16) == chunk_z {
            kept_entities.push(furnace_tag(pos, data));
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

    #[test]
    fn round_trips_26_3_furnace_nbt_fields_and_recipes_used() {
        let mut data = FurnaceData::empty(FurnaceKind::Blasting);
        data.slots[0] = Some(ItemStack::try_new("minecraft:raw_iron", 3, 64).unwrap());
        data.slots[2] = Some(ItemStack::try_new("minecraft:iron_ingot", 1, 64).unwrap());
        data.lit_time_remaining = 750;
        data.lit_total_time = 800;
        data.cooking_time_spent = 45;
        data.cooking_total_time = 100;
        data.recipes_used
            .insert("minecraft:iron_ingot_from_blasting_raw_iron".to_owned(), 1);
        let tag = furnace_tag((4, -60, 2), &data);
        assert_eq!(
            tag.get("id").and_then(Tag::as_str),
            Some("minecraft:blast_furnace")
        );
        assert_eq!(tag.get("speed_multiplier"), Some(&Tag::Float(2.0)));
        assert_eq!(tag.get("lit_total_time").and_then(Tag::as_i32), Some(800));
        let (pos, loaded) = read_furnace_entity(&tag, |_| Some(64)).expect("loaded");
        assert_eq!(pos, (4, -60, 2));
        assert_eq!(loaded, data);
    }

    #[test]
    fn merge_keeps_chests_untouched_while_updating_furnaces() {
        let chest = compound(&[
            ("id", Tag::String("minecraft:chest".to_owned())),
            ("x", Tag::Int(2)),
            ("y", Tag::Int(64)),
            ("z", Tag::Int(2)),
        ]);
        let mut stored =
            BTreeMap::from([("block_entities".to_owned(), Tag::List(vec![chest.clone()]))]);
        let furnaces = BTreeMap::from([((3, 64, 3), FurnaceData::empty(FurnaceKind::Smoking))]);
        merge_furnace_block_entities(&mut stored, 0, 0, &furnaces);
        let list = stored.get("block_entities").and_then(Tag::as_list).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.contains(&chest));
        assert!(
            list.iter()
                .any(|e| e.get("id").and_then(Tag::as_str) == Some("minecraft:smoker"))
        );
    }
}
