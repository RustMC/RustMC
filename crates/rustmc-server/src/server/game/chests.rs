//! Chests, trapped chests, copper chests and barrels: opening, multi-player
//! clicking via `world::container::Window`, lid animations, sounds, breaking
//! drops, distance auto-close and chunk persistence.
//!
//! Why: shared storage containers must stay consistent across multiple viewers,
//! survive disconnects, deaths, movement out of range and server crashes, and
//! load/save in the official 26.3 chunk `block_entities` format.
//! Done: single and double chests (joined only when states carry `type=left`
//! and `type=right` facing the same direction), trapped chests, copper chests
//! and barrels; `Open Screen`, `Set Container Content`, `Set Container Slot`,
//! `Close Container`, `Block Event` lid counts, barrel `open` block state,
//! chest/barrel sounds, solid-block-above check for chests, breaking drops,
//! distance/death/disconnect auto-close, crash-safe container journal and
//! `block_entities` persistence with `kept` unread items.
//! Not done: trapped chest redstone signal, loot tables rolled on first open,
//! ender chests, custom container titles on `Open Screen` (default vanilla
//! translation keys are sent).
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Open Screen, Close
//! Container, Set Container Content, Set Container Slot, Block Event, Sound
//! Effect); double chest slot order, lid events, sounds, auto-close distance
//! and `block_entities` NBT were measured against the official Java 26.3
//! server (docs/PROVENANCE.md).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use super::blocks::{CREATIVE_REACH, EYE_HEIGHT, SURVIVAL_REACH};
use super::clicks::{Claim, ClickPacket};
use super::inventory::{WINDOW_STATES, put_slot};
use super::use_block::{prop, sound_packet, split_state, with_props};
use super::{Game, Player};
use crate::chunk_adapter::StateKind;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::{pack_block_position, put_varint};
use crate::net::framing::Packet;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of;
use crate::storage::container_journal::ContainerEdit;
use crate::storage::containers::{
    CONTAINER_SLOTS, ContainerData, container_tag, read_container_entity,
};
use crate::world::container::{Facts, Layout, PLAYER_STORAGE, Window};
use crate::world::inventory::OFF_HAND_SLOT;

/// Container window ids cycle `1..=100`, matching vanilla's `nextContainerCounter`.
const MAX_WINDOW_ID: u32 = 100;
/// `Block Event` action id 1: number of players viewing a chest.
const CHEST_VIEWER_EVENT: u8 = 1;
/// Extra distance past block interaction range before an open screen closes
/// (`AbstractContainerMenu.stillValid`: interaction range + 4.0).
const STAY_OPEN_EXTRA_REACH: f64 = 4.0;
/// Volume of chest and barrel open/close sounds, measured on 26.3.
const CHEST_SOUND_VOLUME: f32 = 0.5;
/// Base and random span of chest/barrel sound pitch (`0.9..1.0`).
const CHEST_SOUND_PITCH_BASE: f32 = 0.9;
const CHEST_SOUND_PITCH_SPAN: f32 = 0.1;
/// Base hearing range for sounds of volume `<= 1.0`.
const SOUND_BASE_RANGE: f64 = 16.0;
/// Window slot of the off-hand in the player inventory window (`window 0`).
const PLAYER_OFF_HAND_WINDOW_SLOT: i16 = 45;

/// In-memory store of loaded/modified chest and barrel contents.
#[derive(Debug, Default)]
pub(super) struct Containers {
    /// Block entity data keyed by world block position.
    pub blocks: BTreeMap<(i32, i32, i32), ContainerData>,
    /// Chunks whose saved `block_entities` have already been loaded from disk.
    pub loaded_chunks: HashSet<(i32, i32)>,
}

/// An open non-player container screen held by one player.
#[derive(Debug, Clone)]
pub(super) struct OpenWindow {
    pub window_id: u32,
    pub state_id: u32,
    pub kind: OpenKind,
}

impl OpenWindow {
    pub(super) fn next_state(&mut self) -> u32 {
        self.state_id = (self.state_id + 1) % WINDOW_STATES;
        self.state_id
    }
}

/// What kind of screen a player currently has open.
#[derive(Debug, Clone)]
pub(super) enum OpenKind {
    Container(OpenContainer),
}

/// Canonical reference to an open single chest, double chest or barrel.
#[derive(Debug, Clone)]
pub(super) struct OpenContainer {
    /// For single chests/barrels: the block position.
    /// For double chests: the `type=right` half (slots `0..27`).
    pub primary: (i32, i32, i32),
    /// For double chests: the `type=left` half (slots `27..54`).
    pub secondary: Option<(i32, i32, i32)>,
    pub is_barrel: bool,
    /// Bare block identifier (`minecraft:chest`, `minecraft:trapped_chest`,
    /// `minecraft:copper_chest`, `minecraft:barrel`, ...).
    pub block_name: String,
}

impl OpenContainer {
    fn chest_slots(&self) -> usize {
        if self.secondary.is_some() {
            CONTAINER_SLOTS * 2
        } else {
            CONTAINER_SLOTS
        }
    }

    fn contains(&self, pos: (i32, i32, i32)) -> bool {
        self.primary == pos || self.secondary == Some(pos)
    }

    fn slot_to_block(&self, slot: usize) -> Option<((i32, i32, i32), usize)> {
        if slot < CONTAINER_SLOTS {
            Some((self.primary, slot))
        } else if slot < CONTAINER_SLOTS * 2 {
            self.secondary.map(|pos| (pos, slot - CONTAINER_SLOTS))
        } else {
            None
        }
    }

    fn block_to_slot(&self, pos: (i32, i32, i32), local: usize) -> Option<usize> {
        if local >= CONTAINER_SLOTS {
            return None;
        }
        if pos == self.primary {
            Some(local)
        } else if Some(pos) == self.secondary {
            Some(CONTAINER_SLOTS + local)
        } else {
            None
        }
    }
}

/// Whether `base` is any chest block (`chest`, `trapped_chest`, or copper chest).
pub(super) fn is_chest_block(base: &str) -> bool {
    let Some(name) = base.strip_prefix("minecraft:") else {
        return false;
    };
    name == "chest"
        || name == "trapped_chest"
        || name == "copper_chest"
        || name.ends_with("_copper_chest")
}

/// Whether `base` is a barrel.
pub(super) fn is_barrel_block(base: &str) -> bool {
    base == "minecraft:barrel"
}

/// Whether `base` is a container block managed by this module.
pub(super) fn is_container_block(base: &str) -> bool {
    is_chest_block(base) || is_barrel_block(base)
}

/// The chunk `block_entities` `id` stored for block `base`.
fn entity_id_for_block(base: &str) -> &'static str {
    match base {
        "minecraft:barrel" => "minecraft:barrel",
        "minecraft:trapped_chest" => "minecraft:trapped_chest",
        _ => "minecraft:chest",
    }
}

/// Open/close sound event for `base`.
fn container_sound(base: &str, open: bool) -> &'static str {
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    match (name, open) {
        ("barrel", true) => "minecraft:block.barrel.open",
        ("barrel", false) => "minecraft:block.barrel.close",
        ("weathered_copper_chest" | "waxed_weathered_copper_chest", true) => {
            "minecraft:block.copper_chest_weathered.open"
        }
        ("weathered_copper_chest" | "waxed_weathered_copper_chest", false) => {
            "minecraft:block.copper_chest_weathered.close"
        }
        ("oxidized_copper_chest" | "waxed_oxidized_copper_chest", true) => {
            "minecraft:block.copper_chest_oxidized.open"
        }
        ("oxidized_copper_chest" | "waxed_oxidized_copper_chest", false) => {
            "minecraft:block.copper_chest_oxidized.close"
        }
        (n, true) if n == "copper_chest" || n.ends_with("_copper_chest") => {
            "minecraft:block.copper_chest.open"
        }
        (n, false) if n == "copper_chest" || n.ends_with("_copper_chest") => {
            "minecraft:block.copper_chest.close"
        }
        (_, true) => "minecraft:block.chest.open",
        (_, false) => "minecraft:block.chest.close",
    }
}

/// Direction from a `type=right` chest to its `type=left` partner
/// (counter-clockwise from `facing`), measured on the official 26.3 server.
fn ccw_offset(facing: &str) -> Option<(i32, i32)> {
    Some(match facing {
        "north" => (-1, 0),
        "west" => (0, 1),
        "south" => (1, 0),
        "east" => (0, -1),
        _ => return None,
    })
}

/// Direction from a `type=left` chest to its `type=right` partner
/// (clockwise from `facing`), measured on the official 26.3 server.
fn cw_offset(facing: &str) -> Option<(i32, i32)> {
    let (dx, dz) = ccw_offset(facing)?;
    Some((-dx, -dz))
}

/// Whether a block state directly above a chest blocks its lid from opening.
///
/// Matches vanilla's `isRedstoneConductor` check: air, fluids, leaves, glass,
/// slabs, stairs, chests and other non-full or transparent blocks let the lid
/// open; full opaque cubes block it.
pub(super) fn blocks_chest_lid(state_name: &str, kind: Option<StateKind>) -> bool {
    if matches!(
        kind,
        Some(StateKind::Air | StateKind::Fluid | StateKind::Leaves)
    ) {
        return false;
    }
    let (base, _) = split_state(state_name);
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    let non_blocking_exact = matches!(
        name,
        "glass"
            | "tinted_glass"
            | "ice"
            | "frosted_ice"
            | "barrier"
            | "beacon"
            | "spawner"
            | "trial_spawner"
            | "vault"
            | "slime_block"
            | "honey_block"
            | "glowstone"
            | "sea_lantern"
            | "hopper"
            | "cauldron"
            | "water_cauldron"
            | "lava_cauldron"
            | "powder_snow_cauldron"
            | "enchanting_table"
            | "lectern"
            | "brewing_stand"
            | "bell"
            | "campfire"
            | "soul_campfire"
            | "lantern"
            | "soul_lantern"
            | "torch"
            | "wall_torch"
            | "soul_torch"
            | "soul_wall_torch"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "lever"
            | "cobweb"
            | "ladder"
            | "scaffolding"
            | "chain"
            | "iron_bars"
            | "lightning_rod"
            | "end_rod"
            | "redstone_wire"
            | "repeater"
            | "comparator"
            | "tripwire"
            | "tripwire_hook"
            | "snow"
            | "moss_carpet"
            | "pale_moss_carpet"
            | "vine"
            | "glow_lichen"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "cactus"
            | "cake"
            | "farmland"
            | "dirt_path"
            | "soul_sand"
            | "mud"
            | "bamboo"
            | "sugar_cane"
            | "pointed_dripstone"
            | "dragon_egg"
            | "conduit"
            | "heavy_core"
            | "flower_pot"
            | "piston"
            | "sticky_piston"
            | "piston_head"
            | "moving_piston"
    );
    if non_blocking_exact {
        return false;
    }
    let non_blocking_suffix = [
        "_glass",
        "_glass_pane",
        "_slab",
        "_stairs",
        "_fence",
        "_fence_gate",
        "_wall",
        "_door",
        "_trapdoor",
        "_button",
        "_pressure_plate",
        "_carpet",
        "_bed",
        "_chest",
        "_shulker_box",
        "_sign",
        "_wall_sign",
        "_hanging_sign",
        "_banner",
        "_candle",
        "_anvil",
        "_rail",
        "_sapling",
        "_tulip",
        "_orchid",
        "_daisy",
        "_bluet",
        "_allium",
        "_poppy",
        "_dandelion",
        "_amethyst_bud",
        "_cluster",
        "_coral",
        "_coral_fan",
        "_head",
        "_skull",
        "_bars",
        "_chain",
        "_grate",
        "_lantern",
        "_torch",
        "chest",
        "shulker_box",
        "anvil",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix));
    !non_blocking_suffix
}

/// Whether `position` (player feet) is still within `interaction_range + 4.0`
/// of the unit block box at `pos`.
pub(super) fn can_stay_open(position: [f64; 3], mode: GameMode, pos: (i32, i32, i32)) -> bool {
    let reach = match mode {
        GameMode::Creative => CREATIVE_REACH,
        _ => SURVIVAL_REACH,
    } + STAY_OPEN_EXTRA_REACH;
    let eye = [position[0], position[1] + EYE_HEIGHT, position[2]];
    let bx = f64::from(pos.0);
    let by = f64::from(pos.1);
    let bz = f64::from(pos.2);
    let dx = eye[0] - eye[0].clamp(bx, bx + 1.0);
    let dy = eye[1] - eye[1].clamp(by, by + 1.0);
    let dz = eye[2] - eye[2].clamp(bz, bz + 1.0);
    dx * dx + dy * dy + dz * dz <= reach * reach
}

/// Encodes an anonymous network NBT text component `{"translate": key}`.
pub(super) fn put_nbt_translate(key: &str, out: &mut Vec<u8>) {
    const TAG_COMPOUND: u8 = 10;
    const TAG_STRING: u8 = 8;
    const TAG_END: u8 = 0;
    const FIELD: &[u8] = b"translate";
    out.push(TAG_COMPOUND);
    out.push(TAG_STRING);
    out.extend((FIELD.len() as u16).to_be_bytes());
    out.extend(FIELD);
    out.extend((key.len() as u16).to_be_bytes());
    out.extend(key.as_bytes());
    out.push(TAG_END);
}

/// Clientbound `Open Screen` packet.
pub(super) fn open_screen_packet(window_id: u32, menu_type: u32, title_key: &str) -> Packet {
    let mut body = Vec::new();
    put_varint(window_id, &mut body);
    put_varint(menu_type, &mut body);
    put_nbt_translate(title_key, &mut body);
    Packet {
        id: clientbound::OPEN_SCREEN,
        body,
    }
}

/// Clientbound `Close Container` packet.
pub(super) fn container_close_packet(window_id: u32) -> Packet {
    let mut body = Vec::new();
    put_varint(window_id, &mut body);
    Packet {
        id: clientbound::CONTAINER_CLOSE,
        body,
    }
}

/// Clientbound `Block Event` packet (used for chest lid viewer count).
pub(super) fn block_event_packet(
    pos: (i32, i32, i32),
    action_id: u8,
    action_param: u8,
    block_type: u32,
) -> Packet {
    let mut body = pack_block_position(pos.0, pos.1, pos.2)
        .to_be_bytes()
        .to_vec();
    body.push(action_id);
    body.push(action_param);
    put_varint(block_type, &mut body);
    Packet {
        id: clientbound::BLOCK_EVENT,
        body,
    }
}

/// Clientbound `Set Container Content` for any window id.
pub(super) fn container_content_packet(
    window_id: u32,
    state_id: u32,
    slots: &[Option<ItemStack>],
    cursor: Option<&ItemStack>,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
) -> Packet {
    let mut body = Vec::new();
    put_varint(window_id, &mut body);
    put_varint(state_id, &mut body);
    put_varint(slots.len() as u32, &mut body);
    for stack in slots {
        put_slot(stack.as_ref(), ids, dynamic, &mut body);
    }
    put_slot(cursor, ids, dynamic, &mut body);
    Packet {
        id: clientbound::CONTAINER_SET_CONTENT,
        body,
    }
}

/// Clientbound `Set Container Slot` for any window id.
pub(super) fn container_slot_packet(
    window_id: u32,
    state_id: u32,
    slot: i16,
    stack: Option<&ItemStack>,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
) -> Packet {
    let mut body = Vec::new();
    put_varint(window_id, &mut body);
    put_varint(state_id, &mut body);
    body.extend(slot.to_be_bytes());
    put_slot(stack, ids, dynamic, &mut body);
    Packet {
        id: clientbound::CONTAINER_SET_SLOT,
        body,
    }
}

/// Maps a player storage offset `0..36` (main inventory 0..27, hotbar 27..36)
/// to a `PlayerInventory` internal slot index (hotbar 0..9, main 9..36).
pub(super) fn storage_offset_to_inventory_index(offset: usize) -> Option<u8> {
    if offset < 27 {
        Some((offset + 9) as u8)
    } else if offset < PLAYER_STORAGE {
        Some((offset - 27) as u8)
    } else {
        None
    }
}

/// Builds a `Sound Effect` packet at exact 1/8-block coordinates (needed for
/// double chest midpoints).
fn sound_packet_raw(
    sound_id: u32,
    raw_pos: (i32, i32, i32),
    volume: f32,
    pitch: f32,
    seed: i64,
) -> Packet {
    const SOUND_SOURCE_BLOCKS: u32 = 4;
    let mut body = Vec::new();
    put_varint(sound_id.saturating_add(1), &mut body);
    put_varint(SOUND_SOURCE_BLOCKS, &mut body);
    body.extend(raw_pos.0.to_be_bytes());
    body.extend(raw_pos.1.to_be_bytes());
    body.extend(raw_pos.2.to_be_bytes());
    body.extend(volume.to_be_bytes());
    body.extend(pitch.to_be_bytes());
    body.extend(seed.to_be_bytes());
    Packet {
        id: clientbound::SOUND,
        body,
    }
}

impl Player {
    pub(super) fn next_open_window_id(&mut self) -> u32 {
        self.next_window_id = (self.next_window_id % MAX_WINDOW_ID) + 1;
        self.next_window_id
    }

    pub(super) fn read_player_storage(&self) -> Vec<Option<ItemStack>> {
        (0..PLAYER_STORAGE)
            .map(|offset| {
                storage_offset_to_inventory_index(offset)
                    .and_then(|idx| self.inventory.get_slot(idx).cloned())
            })
            .collect()
    }

    pub(super) fn write_player_storage(&mut self, offset: usize, stack: Option<ItemStack>) {
        if let Some(index) = storage_offset_to_inventory_index(offset) {
            let _ = self.inventory.set_slot(index, stack);
        }
    }
}

impl Game {
    /// Ensures saved container block entities for chunk `(cx, cz)` are loaded
    /// from disk into `self.containers`.
    pub(super) fn ensure_chunk_containers(&mut self, cx: i32, cz: i32) {
        if self.containers.loaded_chunks.contains(&(cx, cz)) {
            return;
        }
        self.containers.loaded_chunks.insert((cx, cz));
        match self
            .source
            .files
            .load_chunk_containers(cx, cz, |item| self.items.max_stack(item))
        {
            Ok(loaded) => {
                for (pos, data) in loaded {
                    // Keep any entry already loaded (e.g. replayed from journal).
                    self.containers.blocks.entry(pos).or_insert(data);
                }
            }
            Err(error) => {
                crate::server::log::event(
                    "container_load_failed",
                    &[("cx", &cx), ("cz", &cz), ("error", &error)],
                );
            }
        }
    }

    /// Replays recovered container journal edits on startup.
    pub(super) fn replay_container_edits(&mut self, edits: &[ContainerEdit]) {
        for edit in edits {
            let pos = edit.pos();
            self.ensure_chunk_containers(pos.0.div_euclid(16), pos.2.div_euclid(16));
            match edit {
                ContainerEdit::Set { pos, tag } => {
                    if let Some((_, data)) =
                        read_container_entity(tag, |item| self.items.max_stack(item))
                    {
                        self.containers.blocks.insert(*pos, data);
                        self.store.mark_dirty(pos.0, pos.2);
                    }
                }
                ContainerEdit::Remove { pos } => {
                    self.containers.blocks.remove(pos);
                    self.store.mark_dirty(pos.0, pos.2);
                }
            }
        }
    }

    /// Drops container state for chunks that `ChunkStore` just unloaded.
    pub(super) fn prune_unloaded_containers(&mut self) {
        let store = &self.store;
        self.containers
            .loaded_chunks
            .retain(|chunk| store.column(*chunk).is_some());
        self.containers
            .blocks
            .retain(|pos, _| store.column((pos.0.div_euclid(16), pos.2.div_euclid(16))).is_some());
    }

    /// Tries to open a chest or barrel at `pos`. Returns `true` when the block
    /// is a chest/barrel (even if blocked above, so no held block is placed).
    pub(super) fn try_open_container(
        &mut self,
        id: ConnectionId,
        pos: (i32, i32, i32),
        sequence: u32,
        base: &str,
        props: &str,
    ) -> bool {
        if !is_container_block(base) {
            return false;
        }
        let open = if is_barrel_block(base) {
            OpenContainer {
                primary: pos,
                secondary: None,
                is_barrel: true,
                block_name: base.to_owned(),
            }
        } else {
            let (primary, secondary) = self.resolve_chest_halves(pos, base, props);
            if self.is_chest_blocked(primary) || secondary.is_some_and(|p| self.is_chest_blocked(p))
            {
                if let Some(player) = self.players.get(&id) {
                    player.acknowledge(sequence);
                }
                return true;
            }
            OpenContainer {
                primary,
                secondary,
                is_barrel: false,
                block_name: base.to_owned(),
            }
        };

        let (menu_name, title_key) = if open.is_barrel {
            ("minecraft:generic_9x3", "container.barrel")
        } else if open.secondary.is_some() {
            ("minecraft:generic_9x6", "container.chestDouble")
        } else {
            ("minecraft:generic_9x3", "container.chest")
        };
        let Some(menu_id) = self.ids.menu_id(menu_name) else {
            return false;
        };

        // Close any previously open screen cleanly before opening this one.
        self.close_open_window(id, false);

        self.ensure_chunk_containers(open.primary.0.div_euclid(16), open.primary.2.div_euclid(16));
        if let Some(sec) = open.secondary {
            self.ensure_chunk_containers(sec.0.div_euclid(16), sec.2.div_euclid(16));
        }
        let prev_viewers = self.container_viewer_count(open.primary);

        let mut slots = self.read_container_slots(&open);
        let Some(player) = self.players.get_mut(&id) else {
            return true;
        };
        let window_id = player.next_open_window_id();
        let mut window = OpenWindow {
            window_id,
            state_id: 0,
            kind: OpenKind::Container(open.clone()),
        };
        let state_id = window.next_state();
        slots.extend(player.read_player_storage());
        let cursor = player.held.cursor.clone();
        player.open_window = Some(window);

        let open_pkt = open_screen_packet(window_id, menu_id, title_key);
        let content_pkt = container_content_packet(
            window_id,
            state_id,
            &slots,
            cursor.as_ref(),
            &self.ids,
            &self.dynamic_ids,
        );
        player.handle.send(Outgoing::Packet(open_pkt));
        player.handle.send(Outgoing::Packet(content_pkt));
        player.acknowledge(sequence);

        let new_viewers = prev_viewers + 1;
        self.notify_container_viewers(&open, prev_viewers, new_viewers);
        true
    }

    fn resolve_chest_halves(
        &self,
        pos: (i32, i32, i32),
        base: &str,
        props: &str,
    ) -> ((i32, i32, i32), Option<(i32, i32, i32)>) {
        let Some(chest_type) = prop(props, "type") else {
            return (pos, None);
        };
        let Some(facing) = prop(props, "facing") else {
            return (pos, None);
        };
        let (offset, expected_partner, clicked_is_right) = match chest_type {
            "right" => match ccw_offset(facing) {
                Some(off) => (off, "left", true),
                None => return (pos, None),
            },
            "left" => match cw_offset(facing) {
                Some(off) => (off, "right", false),
                None => return (pos, None),
            },
            _ => return (pos, None),
        };
        let partner = (pos.0 + offset.0, pos.1, pos.2 + offset.1);
        let Some(partner_state) = self.store.block(partner.0, partner.1, partner.2) else {
            return (pos, None);
        };
        let Some(partner_name) = self.source.tables.state_name(partner_state) else {
            return (pos, None);
        };
        let (p_base, p_props) = split_state(partner_name);
        if p_base == base
            && prop(p_props, "facing") == Some(facing)
            && prop(p_props, "type") == Some(expected_partner)
        {
            if clicked_is_right {
                (pos, Some(partner))
            } else {
                (partner, Some(pos))
            }
        } else {
            (pos, None)
        }
    }

    fn is_chest_blocked(&self, pos: (i32, i32, i32)) -> bool {
        let above = (pos.0, pos.1 + 1, pos.2);
        let Some(state) = self.store.block(above.0, above.1, above.2) else {
            return false;
        };
        let Some(name) = self.source.tables.state_name(state) else {
            return false;
        };
        blocks_chest_lid(name, self.source.tables.kind(state))
    }

    fn container_viewer_count(&self, pos: (i32, i32, i32)) -> usize {
        self.players
            .values()
            .filter(|p| {
                matches!(
                    &p.open_window,
                    Some(OpenWindow {
                        kind: OpenKind::Container(c),
                        ..
                    }) if c.contains(pos)
                )
            })
            .count()
    }

    fn notify_container_viewers(&mut self, open: &OpenContainer, prev: usize, now: usize) {
        if open.is_barrel {
            if prev == 0 && now > 0 {
                self.set_barrel_open_state(open.primary, true);
                self.play_container_sound(open, true);
            } else if prev > 0 && now == 0 {
                self.set_barrel_open_state(open.primary, false);
                self.play_container_sound(open, false);
            }
            return;
        }
        if prev == 0 && now > 0 {
            self.play_container_sound(open, true);
        } else if prev > 0 && now == 0 {
            self.play_container_sound(open, false);
        }
        self.broadcast_chest_event(open.primary, &open.block_name, now);
        if let Some(sec) = open.secondary {
            self.broadcast_chest_event(sec, &open.block_name, now);
        }
    }

    fn set_barrel_open_state(&mut self, pos: (i32, i32, i32), open: bool) {
        let Some(current) = self.store.block(pos.0, pos.1, pos.2) else {
            return;
        };
        let Some(state_str) = self.source.tables.state_name(current).map(str::to_owned) else {
            return;
        };
        let (base, props) = split_state(&state_str);
        if !is_barrel_block(base) {
            return;
        }
        let open_str = if open { "true" } else { "false" };
        if prop(props, "open") == Some(open_str) {
            return;
        }
        let next_key = with_props(base, props, &[("open", open_str)]);
        if let Ok(next) = self.source.tables.state(&next_key) {
            let _ = self.set_block(pos, next.id);
        }
    }

    fn broadcast_chest_event(&self, pos: (i32, i32, i32), block_name: &str, viewers: usize) {
        let Some(block_type) = self.ids.block_id(block_name) else {
            return;
        };
        let count = u8::try_from(viewers).unwrap_or(u8::MAX);
        let packet = Arc::new(block_event_packet(
            pos,
            CHEST_VIEWER_EVENT,
            count,
            block_type,
        ));
        let chunk = chunk_of(f64::from(pos.0), f64::from(pos.2));
        for player in self.players.values() {
            if player.view.has_sent(chunk) {
                player.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    fn play_container_sound(&mut self, open: &OpenContainer, opening: bool) {
        let name = container_sound(&open.block_name, opening);
        let Some(sound_id) = self.ids.sound_event_id(name) else {
            return;
        };
        let pitch = CHEST_SOUND_PITCH_BASE + self.random.next_float() * CHEST_SOUND_PITCH_SPAN;
        let seed = self.random.next_long() as i64;
        let (packet, centre) = match open.secondary {
            Some(sec) => {
                let raw = (
                    (open.primary.0 + sec.0).saturating_mul(4).saturating_add(4),
                    open.primary.1.saturating_mul(8).saturating_add(4),
                    (open.primary.2 + sec.2).saturating_mul(4).saturating_add(4),
                );
                let centre = [
                    f64::from(open.primary.0 + sec.0) * 0.5 + 0.5,
                    f64::from(open.primary.1) + 0.5,
                    f64::from(open.primary.2 + sec.2) * 0.5 + 0.5,
                ];
                (
                    sound_packet_raw(sound_id, raw, CHEST_SOUND_VOLUME, pitch, seed),
                    centre,
                )
            }
            None => {
                let centre = [
                    f64::from(open.primary.0) + 0.5,
                    f64::from(open.primary.1) + 0.5,
                    f64::from(open.primary.2) + 0.5,
                ];
                (
                    sound_packet(sound_id, open.primary, CHEST_SOUND_VOLUME, pitch, seed),
                    centre,
                )
            }
        };
        let packet = Arc::new(packet);
        let range_sq = SOUND_BASE_RANGE * SOUND_BASE_RANGE;
        for player in self.players.values() {
            let dist_sq: f64 = player
                .position
                .iter()
                .zip(centre)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            if dist_sq < range_sq {
                player.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    fn read_container_slots(&self, open: &OpenContainer) -> Vec<Option<ItemStack>> {
        let mut slots = Vec::with_capacity(open.chest_slots());
        for pos in std::iter::once(open.primary).chain(open.secondary) {
            match self.containers.blocks.get(&pos) {
                Some(data) => slots.extend(data.slots.iter().cloned()),
                None => slots.extend(std::iter::repeat_n(None, CONTAINER_SLOTS)),
            }
        }
        slots
    }

    /// Handles a `Click Container` packet targeting a player's open non-player
    /// window (`window_id != 0`).
    pub(super) fn click_open_window(&mut self, id: ConnectionId, packet: ClickPacket) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        if player.health.dead {
            return;
        }
        let Some(open_win) = player.open_window.clone() else {
            return;
        };
        if open_win.window_id != packet.window {
            return;
        }
        match open_win.kind {
            OpenKind::Container(open) => self.click_container_window(id, packet, open),
        }
    }

    fn click_container_window(
        &mut self,
        id: ConnectionId,
        packet: ClickPacket,
        open: OpenContainer,
    ) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        if player.game_mode == GameMode::Spectator {
            self.resync_open_window(id);
            return;
        }
        let chest_size = open.chest_slots();
        let mut before = self.read_container_slots(&open);
        before.extend(player.read_player_storage());
        let before_off_hand = player.inventory.get_slot(OFF_HAND_SLOT).cloned();

        let (after, after_off_hand, thrown) = {
            let Some(player) = self.players.get_mut(&id) else {
                return;
            };
            let items = &self.items;
            let worn = |item: &str| items.worn(item).map(|w| w.slot);
            let mut window = Window {
                layout: Layout::Chest(chest_size),
                slots: before.clone(),
                hidden_off_hand: before_off_hand.clone(),
                cursor: player.held.cursor.take(),
                facts: Facts {
                    worn: &worn,
                    creative: player.game_mode == GameMode::Creative,
                },
                thrown: Vec::new(),
            };
            window.click(packet.click, &mut player.held.drag);
            player.held.cursor = window.cursor;
            (window.slots, window.hidden_off_hand, window.thrown)
        };

        // Apply container slot changes and collect blocks modified.
        let mut touched_blocks = Vec::new();
        let mut changed_container_slots = Vec::new();
        for slot in 0..chest_size {
            if before[slot] != after[slot]
                && let Some((bpos, local)) = open.slot_to_block(slot)
            {
                let entity_id = entity_id_for_block(&open.block_name);
                let data = self
                    .containers
                    .blocks
                    .entry(bpos)
                    .or_insert_with(|| ContainerData::empty(entity_id));
                data.slots[local] = after[slot].clone();
                if !touched_blocks.contains(&bpos) {
                    touched_blocks.push(bpos);
                }
                changed_container_slots.push((bpos, local, after[slot].clone()));
            }
        }
        for bpos in touched_blocks {
            self.record_container_change(bpos);
        }

        // Apply player inventory storage & off-hand changes.
        let off_hand_changed = before_off_hand != after_off_hand;
        if let Some(player) = self.players.get_mut(&id) {
            for offset in 0..PLAYER_STORAGE {
                let slot = chest_size + offset;
                if before[slot] != after[slot] {
                    player.write_player_storage(offset, after[slot].clone());
                }
            }
            if off_hand_changed {
                let _ = player
                    .inventory
                    .set_slot(OFF_HAND_SLOT, after_off_hand.clone());
                player.send_window_slot(
                    PLAYER_OFF_HAND_WINDOW_SLOT,
                    after_off_hand.as_ref(),
                    &self.ids,
                    &self.dynamic_ids,
                );
            }
        }

        // Sync the clicking player.
        let ids = &self.ids;
        let agrees = |claim: Claim, stack: &Option<ItemStack>| match (claim, stack) {
            (None, None) => true,
            (Some((item, count, false)), Some(stack)) => {
                stack.components().is_empty()
                    && ids.item_id(stack.item()) == Some(item)
                    && u32::from(stack.count()) == count
            }
            _ => false,
        };
        let synced = self.players.get(&id).is_some_and(|player| {
            player
                .open_window
                .as_ref()
                .is_some_and(|w| w.state_id == packet.state)
                && agrees(packet.cursor, &player.held.cursor)
        });
        if synced {
            if let Some(player) = self.players.get_mut(&id) {
                for (slot, (old, new)) in before.iter().zip(&after).enumerate() {
                    let claim = packet
                        .changed
                        .iter()
                        .find(|(changed, _)| usize::try_from(*changed) == Ok(slot));
                    let right = match claim {
                        Some((_, claim)) => agrees(*claim, new),
                        None => old == new,
                    };
                    if !right && let Some(win) = &mut player.open_window {
                        let wid = win.window_id;
                        let st = win.next_state();
                        player.handle.send(Outgoing::Packet(container_slot_packet(
                            wid,
                            st,
                            slot as i16,
                            new.as_ref(),
                            ids,
                            &self.dynamic_ids,
                        )));
                    }
                }
            }
        } else {
            self.resync_open_window(id);
        }

        // Sync every OTHER viewer watching an overlapping container block.
        if !changed_container_slots.is_empty() {
            for (&other_id, other) in &mut self.players {
                if other_id == id {
                    continue;
                }
                let Some(win) = &mut other.open_window else {
                    continue;
                };
                let OpenKind::Container(other_open) = &win.kind;
                let mut updates = Vec::new();
                for (bpos, local, stack) in &changed_container_slots {
                    if let Some(other_slot) = other_open.block_to_slot(*bpos, *local) {
                        updates.push((other_slot, stack.as_ref()));
                    }
                }
                for (other_slot, stack) in updates {
                    let wid = win.window_id;
                    let st = win.next_state();
                    other.handle.send(Outgoing::Packet(container_slot_packet(
                        wid,
                        st,
                        other_slot as i16,
                        stack,
                        &self.ids,
                        &self.dynamic_ids,
                    )));
                }
            }
        }

        for stack in thrown {
            self.throw(id, stack);
        }
    }

    fn record_container_change(&mut self, pos: (i32, i32, i32)) {
        self.store.mark_dirty(pos.0, pos.2);
        if let Some(data) = self.containers.blocks.get(&pos) {
            let edit = ContainerEdit::Set {
                pos,
                tag: container_tag(pos, data),
            };
            if let Err(error) = self.container_journal.append(&edit) {
                crate::server::log::event("container_journal_failed", &[("error", &error)]);
            }
        }
    }

    /// Sends full `Set Container Content` for `id`'s currently open window.
    pub(super) fn resync_open_window(&mut self, id: ConnectionId) {
        let Some(open_win) = self.players.get(&id).and_then(|p| p.open_window.clone()) else {
            return;
        };
        let OpenKind::Container(open) = open_win.kind;
        let mut slots = self.read_container_slots(&open);
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        slots.extend(player.read_player_storage());
        let cursor = player.held.cursor.clone();
        let Some(win) = &mut player.open_window else {
            return;
        };
        let wid = win.window_id;
        let st = win.next_state();
        let pkt = container_content_packet(
            wid,
            st,
            &slots,
            cursor.as_ref(),
            &self.ids,
            &self.dynamic_ids,
        );
        player.handle.send(Outgoing::Packet(pkt));
    }

    /// Closes `id`'s open non-player window (if any), returning cursor items
    /// to inventory (throwing overflow), updating chest lids / barrel state,
    /// and optionally sending `Close Container` to the client.
    pub(super) fn close_open_window(&mut self, id: ConnectionId, notify_client: bool) -> bool {
        let closed = self
            .players
            .get_mut(&id)
            .and_then(|player| player.open_window.take());
        let Some(open_win) = closed else {
            return false;
        };
        if notify_client && let Some(player) = self.players.get(&id) {
            player
                .handle
                .send(Outgoing::Packet(container_close_packet(open_win.window_id)));
        }
        // Return cursor (and clear any drag) so nothing is ever lost or duplicated.
        self.put_held_back(id);
        match open_win.kind {
            OpenKind::Container(open) => {
                let now = self.container_viewer_count(open.primary);
                self.notify_container_viewers(&open, now + 1, now);
            }
        }
        true
    }

    /// Per-tick validation of open windows: closes screens when the block
    /// disappeared, the player died/switched to Spectator, or walked too far.
    pub(super) fn tick_open_windows(&mut self) {
        let mut to_close = Vec::new();
        for (&id, player) in &self.players {
            let Some(win) = &player.open_window else {
                continue;
            };
            let valid = match &win.kind {
                OpenKind::Container(open) => {
                    !player.health.dead
                        && player.game_mode != GameMode::Spectator
                        && self.container_block_intact(open)
                        && (can_stay_open(player.position, player.game_mode, open.primary)
                            || open.secondary.is_some_and(|sec| {
                                can_stay_open(player.position, player.game_mode, sec)
                            }))
                }
            };
            if !valid {
                to_close.push(id);
            }
        }
        for id in to_close {
            self.close_open_window(id, true);
        }
    }

    fn container_block_intact(&self, open: &OpenContainer) -> bool {
        let matches_block = |pos: (i32, i32, i32)| {
            self.store
                .block(pos.0, pos.1, pos.2)
                .and_then(|st| self.source.tables.state_name(st))
                .is_some_and(|name| split_state(name).0 == open.block_name)
        };
        matches_block(open.primary) && open.secondary.is_none_or(matches_block)
    }

    /// Called when a block at `pos` changes from `old_state` to `new_state`.
    /// If a chest or barrel was broken/replaced by another block type, closes
    /// viewers, drops all contained items and removes its block entity.
    pub(super) fn on_block_broken_container(&mut self, pos: (i32, i32, i32), old_state: u32) {
        let Some(old_name) = self.source.tables.state_name(old_state).map(str::to_owned) else {
            return;
        };
        let (base, _) = split_state(&old_name);
        if !is_container_block(base) {
            return;
        }
        // Close every player currently viewing this container block.
        let viewers: Vec<ConnectionId> = self
            .players
            .iter()
            .filter_map(|(&pid, p)| {
                matches!(
                    &p.open_window,
                    Some(OpenWindow {
                        kind: OpenKind::Container(c),
                        ..
                    }) if c.contains(pos)
                )
                .then_some(pid)
            })
            .collect();
        for viewer in viewers {
            self.close_open_window(viewer, true);
        }
        self.ensure_chunk_containers(pos.0.div_euclid(16), pos.2.div_euclid(16));
        if let Some(data) = self.containers.blocks.remove(&pos) {
            self.store.mark_dirty(pos.0, pos.2);
            if let Err(error) = self
                .container_journal
                .append(&ContainerEdit::Remove { pos })
            {
                crate::server::log::event("container_journal_failed", &[("error", &error)]);
            }
            for stack in data.slots.into_iter().flatten() {
                self.spawn_item(stack, pos);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_chests_barrels_and_sounds() {
        assert!(is_chest_block("minecraft:chest"));
        assert!(is_chest_block("minecraft:trapped_chest"));
        assert!(is_chest_block("minecraft:copper_chest"));
        assert!(is_chest_block("minecraft:waxed_oxidized_copper_chest"));
        assert!(!is_chest_block("minecraft:ender_chest"));
        assert!(is_barrel_block("minecraft:barrel"));
        assert!(!is_container_block("minecraft:stone"));
        assert_eq!(
            container_sound("minecraft:chest", true),
            "minecraft:block.chest.open"
        );
        assert_eq!(
            container_sound("minecraft:trapped_chest", false),
            "minecraft:block.chest.close"
        );
        assert_eq!(
            container_sound("minecraft:barrel", true),
            "minecraft:block.barrel.open"
        );
        assert_eq!(
            container_sound("minecraft:weathered_copper_chest", false),
            "minecraft:block.copper_chest_weathered.close"
        );
        assert_eq!(
            container_sound("minecraft:waxed_oxidized_copper_chest", true),
            "minecraft:block.copper_chest_oxidized.open"
        );
    }

    #[test]
    fn double_chest_partner_offsets_match_measured_26_3_directions() {
        assert_eq!(ccw_offset("north"), Some((-1, 0)));
        assert_eq!(ccw_offset("south"), Some((1, 0)));
        assert_eq!(ccw_offset("east"), Some((0, -1)));
        assert_eq!(ccw_offset("west"), Some((0, 1)));
        assert_eq!(cw_offset("north"), Some((1, 0)));
        assert_eq!(cw_offset("south"), Some((-1, 0)));
        assert_eq!(cw_offset("east"), Some((0, 1)));
        assert_eq!(cw_offset("west"), Some((0, -1)));
    }

    #[test]
    fn solid_blocks_block_chest_lid_while_air_glass_and_slabs_do_not() {
        assert!(blocks_chest_lid("minecraft:stone", Some(StateKind::Solid)));
        assert!(blocks_chest_lid(
            "minecraft:oak_planks",
            Some(StateKind::Solid)
        ));
        assert!(!blocks_chest_lid("minecraft:air", Some(StateKind::Air)));
        assert!(!blocks_chest_lid("minecraft:water", Some(StateKind::Fluid)));
        assert!(!blocks_chest_lid(
            "minecraft:oak_leaves",
            Some(StateKind::Leaves)
        ));
        assert!(!blocks_chest_lid("minecraft:glass", Some(StateKind::Solid)));
        assert!(!blocks_chest_lid(
            "minecraft:oak_slab[type=bottom]",
            Some(StateKind::Solid)
        ));
        assert!(!blocks_chest_lid(
            "minecraft:chest[facing=north,type=single]",
            Some(StateKind::Solid)
        ));
    }

    #[test]
    fn auto_close_distance_matches_measured_26_3_threshold() {
        let chest = (2, -60, 2);
        // Official 26.3 server kept open at z=-6.2 and closed at z=-6.5.
        assert!(can_stay_open([2.5, -60.0, -6.2], GameMode::Survival, chest));
        assert!(!can_stay_open(
            [2.5, -60.0, -6.5],
            GameMode::Survival,
            chest
        ));
        assert!(can_stay_open([2.5, -60.0, -6.5], GameMode::Creative, chest));
        assert!(!can_stay_open(
            [2.5, -60.0, -7.2],
            GameMode::Creative,
            chest
        ));
    }

    #[test]
    fn open_screen_and_block_event_packets_match_measured_bytes() {
        let open = open_screen_packet(1, 2, "container.chest");
        assert_eq!(open.id, clientbound::OPEN_SCREEN);
        let mut expected = vec![1, 2];
        expected.extend([0x0a, 0x08, 0x00, 0x09]);
        expected.extend(b"translate");
        expected.extend([0x00, 0x0f]);
        expected.extend(b"container.chest");
        expected.push(0x00);
        assert_eq!(open.body, expected);

        let ev = block_event_packet((2, -60, 2), 1, 1, 245);
        assert_eq!(ev.id, clientbound::BLOCK_EVENT);
        let mut exp_ev = pack_block_position(2, -60, 2).to_be_bytes().to_vec();
        exp_ev.extend([1, 1]);
        put_varint(245, &mut exp_ev);
        assert_eq!(ev.body, exp_ev);
    }

    #[test]
    fn storage_offset_maps_main_then_hotbar() {
        assert_eq!(storage_offset_to_inventory_index(0), Some(9));
        assert_eq!(storage_offset_to_inventory_index(26), Some(35));
        assert_eq!(storage_offset_to_inventory_index(27), Some(0));
        assert_eq!(storage_offset_to_inventory_index(35), Some(8));
        assert_eq!(storage_offset_to_inventory_index(36), None);
    }
}
