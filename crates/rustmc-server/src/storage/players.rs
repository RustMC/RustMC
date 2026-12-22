//! Player files: what is kept for a player between sessions.
//!
//! Why: players expect to come back as they left, and a world moved here
//! from the official server must keep what its players own.
//! Done: position, rotation, game mode, flying, an unfinished fall, health,
//! food, saturation, experience, the selected slot, the inventory with armor and off
//! hand. Every tag RustMC does not model is kept, and so is a stack it
//! cannot read (see `items::Unread`).
//! TODO: effects, the ender chest and other dimensions; their tags stay as the
//! official server wrote them.
//!
//! Sources: files written by the official 26.3 server (docs/PROVENANCE.md,
//! player files); minecraft.wiki `Player.dat format`.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::chunk::DATA_VERSION;
use super::items::{read_stack, stack_tag};
use super::nbt::Tag;
use super::world_files::{StorageError, WorldFiles, read_gzip_nbt, write_gzip_nbt};
use crate::server::join::GameMode;
use crate::world::inventory::{
    ALL_SLOTS, CHEST_SLOT, FEET_SLOT, HEAD_SLOT, LEGS_SLOT, OFF_HAND_SLOT, PlayerInventory,
    TOTAL_SLOTS,
};

/// Largest coordinate a saved player position may have: the world border's
/// maximum distance from the origin (minecraft.wiki `World border`).
pub const MAX_SAVED_COORDINATE: f64 = 30_000_000.0;
/// A player's full health and food, and the saturation they start with.
pub const FULL_HEALTH: f32 = 20.0;
pub const FULL_FOOD: u32 = 20;
pub const START_SATURATION: f32 = 5.0;
/// Air of a player who has not been under water, in ticks.
pub const FULL_AIR: i32 = 300;
/// The least air a player can have; drowning hurts when it is reached.
pub const MIN_AIR: i32 = -20;
/// The burning timer of a player who is not burning.
pub const NOT_BURNING: i32 = -20;
/// The most ticks of frost a player gathers in powder snow.
pub const FULLY_FROZEN: i32 = 140;

/// Names of the armor and off-hand slots in the `equipment` tag.
const EQUIPMENT: [(u8, &str); 5] = [
    (FEET_SLOT, "feet"),
    (LEGS_SLOT, "legs"),
    (CHEST_SLOT, "chest"),
    (HEAD_SLOT, "head"),
    (OFF_HAND_SLOT, "offhand"),
];

/// The tag of a player's frost.
pub const FROZEN_TAG: &str = "TicksFrozen";
/// RustMC's own tag for unreadable stacks that found no free slot.
const WITHOUT_ROOM: &str = "rustmc:stacks_without_room";

/// A stored stack RustMC cannot read, kept as it was for the next save.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptStack {
    pub slot: u8,
    pub tag: Tag,
}

/// Whether one of the stacks in `kept` is in `slot`.
pub(super) fn is_reserved(kept: &[KeptStack], slot: usize) -> bool {
    kept.iter().any(|stack| usize::from(stack.slot) == slot)
}

/// What is kept for a player between sessions.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerData {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub game_mode: GameMode,
    pub flying: bool,
    /// Blocks fallen so far when the player left in mid-air.
    pub fall_distance: f64,
    pub health: f32,
    /// Ticks of breath left.
    pub air: i32,
    /// Ticks left burning when above 0.
    pub fire: i32,
    /// Ticks spent in powder snow, up to [`FULLY_FROZEN`].
    pub frozen: i32,
    pub food: u32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub food_tick_timer: u32,
    pub xp_level: u32,
    pub xp_progress: f32,
    pub xp_total: u32,
    pub inventory: PlayerInventory,
    /// Stacks to put back into their slots when saving.
    pub kept: Vec<KeptStack>,
    /// The tags the file had when it was read, without the items. Those that
    /// RustMC does not model go back into the file.
    pub other: Arc<BTreeMap<String, Tag>>,
}

impl PlayerData {
    /// A fresh, healthy player with nothing in their inventory.
    pub fn new(position: [f64; 3], game_mode: GameMode) -> Self {
        Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            game_mode,
            flying: game_mode == GameMode::Spectator,
            fall_distance: 0.0,
            health: FULL_HEALTH,
            air: FULL_AIR,
            fire: NOT_BURNING,
            frozen: 0,
            food: FULL_FOOD,
            saturation: START_SATURATION,
            exhaustion: 0.0,
            food_tick_timer: 0,
            xp_level: 0,
            xp_progress: 0.0,
            xp_total: 0,
            inventory: PlayerInventory::new(),
            kept: Vec::new(),
            other: Arc::default(),
        }
    }
}

fn mode_from(id: i32) -> Option<GameMode> {
    [
        GameMode::Survival,
        GameMode::Creative,
        GameMode::Adventure,
        GameMode::Spectator,
    ]
    .into_iter()
    .find(|mode| *mode as i32 == id)
}

/// The numbers of a list of exactly `N` tags that `read` accepts.
fn numbers<T, const N: usize>(
    tag: Option<&Tag>,
    read: impl Fn(&Tag) -> Option<T>,
) -> Option<[T; N]> {
    let values: Option<Vec<T>> = tag?.as_list()?.iter().map(read).collect();
    values?.try_into().ok()
}

fn finite_float(tag: &Tag) -> Option<f32> {
    match tag {
        Tag::Float(value) if value.is_finite() => Some(*value),
        _ => None,
    }
}

impl WorldFiles {
    /// A player's saved state, if they played here before. `max_stack` gives
    /// an item's stack size, or `None` for an item that does not exist.
    ///
    /// A position beyond the world border is malformed: no player can stand
    /// there, and chunk arithmetic around it would overflow. Tags other than
    /// the position, rotation and game mode may be missing; a player file
    /// from before they were saved reads as a fresh player's.
    pub fn load_player(
        &self,
        uuid: &[u8; 16],
        max_stack: impl Fn(&str) -> Option<u16>,
    ) -> Result<Option<PlayerData>, StorageError> {
        let path = self.player_path(uuid);
        let Some(tag) = read_gzip_nbt(&path)? else {
            return Ok(None);
        };
        let malformed = |what| StorageError::Malformed(path.clone(), what);
        let position = numbers(tag.get("Pos"), |value| match value {
            Tag::Double(d) if d.is_finite() && d.abs() <= MAX_SAVED_COORDINATE => Some(*d),
            _ => None,
        })
        .ok_or_else(|| malformed("Pos"))?;
        let [yaw, pitch] =
            numbers(tag.get("Rotation"), finite_float).ok_or_else(|| malformed("Rotation"))?;
        let game_mode = tag
            .get("playerGameType")
            .and_then(Tag::as_i32)
            .and_then(mode_from)
            .ok_or_else(|| malformed("playerGameType"))?;
        let fresh = PlayerData::new(position, game_mode);
        let optional = |name, otherwise: f32| match tag.get(name) {
            Some(value) => finite_float(value).ok_or_else(|| malformed(name)),
            None => Ok(otherwise),
        };
        let short = |name, otherwise: i32| match tag.get(name) {
            Some(value) => value.as_i32().ok_or_else(|| malformed(name)),
            None => Ok(otherwise),
        };
        let mut data = PlayerData {
            yaw,
            pitch,
            health: optional("Health", fresh.health)?.clamp(0.0, FULL_HEALTH),
            air: short("Air", fresh.air)?.clamp(MIN_AIR, FULL_AIR),
            fire: short("Fire", fresh.fire)?.clamp(NOT_BURNING, i32::from(i16::MAX)),
            frozen: short(FROZEN_TAG, fresh.frozen)?.clamp(0, FULLY_FROZEN),
            saturation: optional("foodSaturationLevel", fresh.saturation)?
                .clamp(0.0, FULL_FOOD as f32),
            exhaustion: optional("foodExhaustionLevel", fresh.exhaustion)?.clamp(0.0, 40.0),
            food_tick_timer: match tag.get("foodTickTimer") {
                Some(timer) => timer
                    .as_i32()
                    .and_then(|t| u32::try_from(t).ok())
                    .ok_or_else(|| malformed("foodTickTimer"))?,
                None => fresh.food_tick_timer,
            },
            food: match tag.get("foodLevel") {
                Some(level) => level
                    .as_i32()
                    .and_then(|level| u32::try_from(level).ok())
                    .ok_or_else(|| malformed("foodLevel"))?
                    .min(FULL_FOOD),
                None => fresh.food,
            },
            xp_level: match tag.get("XpLevel") {
                Some(level) => level
                    .as_i32()
                    .and_then(|level| u32::try_from(level).ok())
                    .ok_or_else(|| malformed("XpLevel"))?,
                None => 0,
            },
            xp_progress: optional("XpP", 0.0)?.clamp(0.0, 0.99999),
            xp_total: match tag.get("XpTotal") {
                Some(total) => total
                    .as_i32()
                    .and_then(|total| u32::try_from(total).ok())
                    .ok_or_else(|| malformed("XpTotal"))?,
                None => 0,
            },
            fall_distance: match tag.get("fall_distance") {
                Some(Tag::Double(distance)) if distance.is_finite() => distance.max(0.0),
                Some(_) => return Err(malformed("fall_distance")),
                None => 0.0,
            },
            flying: match tag.get("abilities").and_then(|all| all.get("flying")) {
                Some(flag) => flag.as_i32() == Some(1),
                None => fresh.flying,
            },
            ..fresh
        };
        let held = tag.get("SelectedItemSlot").and_then(Tag::as_i32);
        if let Some(held) = held.and_then(|slot| u8::try_from(slot).ok()) {
            data.inventory
                .set_held_slot(held)
                .map_err(|_| malformed("SelectedItemSlot"))?;
        }
        for (slot, stack) in stored_stacks(&tag).ok_or_else(|| malformed("Inventory"))? {
            match read_stack(stack, &max_stack) {
                Ok(stack) => data
                    .inventory
                    .set_slot(slot, Some(stack))
                    .map_err(|_| malformed("Inventory"))?,
                Err(_) => data.kept.push(KeptStack {
                    slot,
                    tag: stack.clone(),
                }),
            }
        }
        // These wait until a slot is free; then the next load tries them.
        for stack in tag.get(WITHOUT_ROOM).and_then(Tag::as_list).unwrap_or(&[]) {
            let slot = stack.get("Slot").and_then(Tag::as_i32);
            let slot = slot.and_then(|slot| u8::try_from(slot).ok()).unwrap_or(0);
            data.kept.push(KeptStack {
                slot,
                tag: stack.clone(),
            });
        }
        if let Tag::Compound(mut tags) = tag {
            tags.remove("Inventory");
            tags.remove(WITHOUT_ROOM);
            data.other = Arc::new(tags);
        }
        Ok(Some(data))
    }

    /// Saves a player's state into their file.
    pub fn save_player(&self, uuid: &[u8; 16], player: &PlayerData) -> Result<(), StorageError> {
        self.write_player_file(uuid, &player_file(player))
    }

    /// Writes a whole player file, as [`player_file`] made it.
    pub fn write_player_file(&self, uuid: &[u8; 16], tag: &Tag) -> Result<(), StorageError> {
        write_gzip_nbt(&self.player_path(uuid), tag)
    }
}

/// The whole player file with `player`'s state in it, and with the tags of
/// the file it was read from that RustMC does not model.
pub fn player_file(player: &PlayerData) -> Tag {
    let mut tags = player.other.as_ref().clone();
    let (inventory, worn, without_room) = stacks_to_store(player);
    // Other equipment a file may hold is kept.
    let mut equipment = match tags.remove("equipment") {
        Some(Tag::Compound(equipment)) => equipment,
        _ => BTreeMap::new(),
    };
    equipment.retain(|name, _| EQUIPMENT.iter().all(|(_, known)| known != name));
    equipment.extend(worn);
    let mut abilities = match tags.remove("abilities") {
        Some(Tag::Compound(abilities)) => abilities,
        _ => BTreeMap::new(),
    };
    abilities.insert("flying".to_owned(), Tag::Byte(i8::from(player.flying)));
    let modelled = [
        ("DataVersion", Tag::Int(DATA_VERSION)),
        (
            "Pos",
            Tag::List(player.position.iter().map(|v| Tag::Double(*v)).collect()),
        ),
        (
            "Rotation",
            Tag::List(vec![Tag::Float(player.yaw), Tag::Float(player.pitch)]),
        ),
        ("playerGameType", Tag::Int(player.game_mode as i32)),
        ("Dimension", Tag::String("minecraft:overworld".to_owned())),
        ("abilities", Tag::Compound(abilities)),
        ("fall_distance", Tag::Double(player.fall_distance)),
        ("Health", Tag::Float(player.health)),
        ("Air", Tag::Short(player.air as i16)),
        ("Fire", Tag::Short(player.fire as i16)),
        ("foodLevel", Tag::Int(player.food as i32)),
        ("foodSaturationLevel", Tag::Float(player.saturation)),
        ("foodExhaustionLevel", Tag::Float(player.exhaustion)),
        ("foodTickTimer", Tag::Int(player.food_tick_timer as i32)),
        ("XpLevel", Tag::Int(player.xp_level as i32)),
        ("XpP", Tag::Float(player.xp_progress)),
        ("XpTotal", Tag::Int(player.xp_total as i32)),
        (
            "SelectedItemSlot",
            Tag::Int(i32::from(player.inventory.held_slot())),
        ),
        ("Inventory", Tag::List(inventory)),
        ("equipment", Tag::Compound(equipment)),
    ];
    if !without_room.is_empty() {
        tags.insert(WITHOUT_ROOM.to_owned(), Tag::List(without_room));
    }
    tags.extend(modelled.map(|(name, tag)| (name.to_owned(), tag)));
    // Official files only have this tag for players who are cold.
    if player.frozen > 0 {
        tags.insert(FROZEN_TAG.to_owned(), Tag::Int(player.frozen));
    } else {
        tags.remove(FROZEN_TAG);
    }
    Tag::Compound(tags)
}

/// `stack` with its `Slot` tag set, which worn stacks do not have.
fn with_slot(stack: &Tag, slot: u8) -> Tag {
    let mut stack = stack.clone();
    if let Tag::Compound(tags) = &mut stack {
        tags.insert("Slot".to_owned(), Tag::Byte(slot as i8));
    }
    stack
}

/// Every stored stack with its slot, or `None` when the tags that hold them
/// are malformed.
fn stored_stacks(player: &Tag) -> Option<Vec<(u8, &Tag)>> {
    let mut stacks = Vec::new();
    if let Some(inventory) = player.get("Inventory") {
        for stack in inventory.as_list()? {
            let slot = u8::try_from(stack.get("Slot")?.as_i32()?).ok()?;
            if !TOTAL_SLOTS.contains(&slot) {
                return None;
            }
            stacks.push((slot, stack));
        }
    }
    if let Some(equipment) = player.get("equipment") {
        for (slot, name) in EQUIPMENT {
            if let Some(stack) = equipment.get(name) {
                stacks.push((slot, stack));
            }
        }
    }
    Some(stacks)
}

/// The `Inventory` list and the `equipment` compound. A kept stack returns to
/// its slot, or to the first free one when the player has used its slot. The
/// last list has those for which there is no room.
fn stacks_to_store(player: &PlayerData) -> (Vec<Tag>, BTreeMap<String, Tag>, Vec<Tag>) {
    let mut slots: BTreeMap<u8, Tag> = ALL_SLOTS
        .zip(player.inventory.all_slots())
        .filter_map(|(slot, stack)| Some((slot, stack_tag(stack.as_ref()?))))
        .collect();
    let mut without_room = Vec::new();
    for KeptStack { slot, tag } in &player.kept {
        let free = std::iter::once(*slot)
            .chain(TOTAL_SLOTS)
            .find(|slot| !slots.contains_key(slot));
        match free {
            Some(free) => {
                slots.insert(free, tag.clone());
            }
            None => without_room.push(with_slot(tag, *slot)),
        }
    }
    let mut inventory = Vec::new();
    let mut equipment = BTreeMap::new();
    for (slot, tag) in slots {
        let Tag::Compound(mut tag) = tag else {
            continue;
        };
        tag.remove("Slot");
        match EQUIPMENT.iter().find(|(known, _)| *known == slot) {
            Some((_, name)) => {
                equipment.insert((*name).to_owned(), Tag::Compound(tag));
            }
            None => {
                tag.insert("Slot".to_owned(), Tag::Byte(slot as i8));
                inventory.push(Tag::Compound(tag));
            }
        }
    }
    (inventory, equipment, without_room)
}

#[cfg(test)]
mod tests;
