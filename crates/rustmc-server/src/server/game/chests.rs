//! Chests, trapped chests, copper chests and barrels: opening, multi-player
//! clicking via `world::container::Window`, lid animations, sounds, breaking
//! drops, distance auto-close and chunk persistence.
//!
//! Why: shared storage containers must stay consistent across multiple viewers,
//! survive disconnects, deaths, movement out of range and server crashes, and
//! load/save in the official 26.3 chunk `block_entities` format.
//! Done: single and double chests (`placement` says which belong together, and
//! they are joined and split here as blocks change), trapped chests, copper chests
//! and barrels; `Open Screen`, `Set Container Content`, `Set Container Slot`,
//! `Close Container`, `Block Event` lid counts, barrel `open` block state,
//! chest/barrel sounds, solid-block-above check for chests, breaking drops,
//! distance/death/disconnect auto-close, crash-safe journal and
//! `block_entities` persistence with `kept` unread items.
//! TODO: trapped chest redstone signal, loot tables rolled on first open, ender
//! chests, custom container titles on `Open Screen` (default vanilla
//! translation keys are sent).
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Open Screen, Close
//! Container, Set Container Content, Set Container Slot, Block Event, Sound
//! Effect); double chest slot order, lid events, sounds, auto-close distance
//! and `block_entities` NBT were measured against the official Java 26.3
//! server (docs/PROVENANCE.md).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use super::Game;
use super::clicks::{BlockWindowClick, ClickPacket};
use super::use_block::{block_centre, prop, split_state, with_props};
use super::windows::{
    OpenKind, OpenWindow, container_content_packet, container_slot_packet, open_screen_packet,
};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::{pack_block_position, put_varint};
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::placement::{self, is_chest_block};
use crate::server::world::view::chunk_of;
use crate::server::world::view::chunk_of_block;
use crate::storage::containers::{
    CONTAINER_SLOTS, ContainerData, entity_id_for_block, read_container_entity,
};
use crate::storage::furnaces::read_furnace_entity;
use crate::storage::journal::Edit;
use crate::storage::nbt::Tag;
use crate::storage::signs::Sign;
use crate::storage::world_files::StorageError;
use crate::vanilla::feature::BlockTags;
use crate::world::container::Layout;

/// `Block Event` action id 1: number of players viewing a chest.
const CHEST_VIEWER_EVENT: u8 = 1;
/// Volume of chest and barrel open/close sounds, measured on 26.3.
const CHEST_SOUND_VOLUME: f32 = 0.5;
/// Base and random span of chest/barrel sound pitch (`0.9..1.0`).
const CHEST_SOUND_PITCH_BASE: f32 = 0.9;
const CHEST_SOUND_PITCH_SPAN: f32 = 0.1;

/// World block coordinate `(x, y, z)`.
type BlockPos = (i32, i32, i32);

/// In-memory store of loaded/modified chest and barrel contents.
#[derive(Debug, Default)]
pub(super) struct Containers {
    /// Block entity data keyed by world block position.
    pub blocks: BTreeMap<(i32, i32, i32), ContainerData>,
    /// Chunks whose saved `block_entities` have already been loaded from disk.
    pub loaded_chunks: HashSet<(i32, i32)>,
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

/// Whether `base` is a barrel.
pub(super) fn is_barrel_block(base: &str) -> bool {
    base == "minecraft:barrel"
}

/// Whether `base` is a container block managed by this module.
pub(super) fn is_container_block(base: &str, tags: &BlockTags) -> bool {
    is_chest_block(base, tags) || is_barrel_block(base)
}

/// Open/close sound event for `base`. Measured on the official 26.3 server for
/// all eleven kinds: copper chests sound by how far they have weathered,
/// waxed or not, and the first two stages share one sound.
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

/// Full blocks that still let a chest lid open, besides leaves, glass and
/// ice, which their tags give.
const SEE_THROUGH: [&str; 9] = [
    "beacon",
    "chorus_flower",
    "glowstone",
    "sea_lantern",
    "observer",
    "piston",
    "sticky_piston",
    "redstone_block",
    "tnt",
];
/// Blocks lower than their cell that still keep a chest shut.
const LOW_BUT_BLOCKING: [&str; 2] = ["mud", "soul_sand"];

/// Whether the block above a chest keeps it shut. Measured with each of the
/// 1,283 blocks above a chest on the official 26.3 server: it stays shut under
/// 397 of them. Those are the two in [`LOW_BUT_BLOCKING`] and the full blocks
/// except leaves, `impermeable` blocks other than barriers (glass), `ice`
/// blocks other than packed and blue ice, copper grates and bulbs, and
/// [`SEE_THROUGH`]. This rule gave the measured answer for all 1,283
/// (docs/PROVENANCE.md).
pub(super) fn blocks_chest_lid(state_name: &str, tags: &BlockTags) -> bool {
    let (base, _) = split_state(state_name);
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    if LOW_BUT_BLOCKING.contains(&name) {
        return true;
    }
    let see_through = tags.contains("minecraft:leaves", base)
        || (tags.contains("minecraft:impermeable", base) && name != "barrier")
        || (tags.contains("minecraft:ice", base) && !matches!(name, "packed_ice" | "blue_ice"))
        || name.ends_with("copper_grate")
        || name.ends_with("copper_bulb")
        || SEE_THROUGH.contains(&name);
    !see_through && placement::is_full_block(state_name, tags)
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

impl Game {
    /// Loads the saved container block entities of chunk `(cx, cz)` once.
    /// A read that fails is not counted as loaded, so the chunk is never
    /// saved without its contents and the read is tried again.
    pub(super) fn try_ensure_chunk_containers(
        &mut self,
        (cx, cz): (i32, i32),
    ) -> Result<(), StorageError> {
        if self.containers.loaded_chunks.contains(&(cx, cz)) {
            return Ok(());
        }
        let loaded = self
            .source
            .files
            .load_chunk_containers(cx, cz, |item| self.items.max_stack(item))?;
        self.containers.loaded_chunks.insert((cx, cz));
        for (pos, data) in loaded {
            // Keep any entry already there, such as one replayed from the journal.
            self.containers.blocks.entry(pos).or_insert(data);
        }
        Ok(())
    }

    /// Takes over what the chests and furnaces of a chunk hold, as the chunk
    /// worker read it, so the file is not opened again on the game thread.
    pub(super) fn add_saved_block_entities(&mut self, chunk: (i32, i32), entities: &[Tag]) {
        let containers = self.containers.loaded_chunks.insert(chunk);
        let furnaces = self.furnaces.loaded_chunks.insert(chunk);
        let max_stack = |item: &str| self.items.max_stack(item);
        for tag in entities {
            // Keep any entry already there, such as one replayed from the journal.
            if let Some((pos, data)) = read_container_entity(tag, max_stack) {
                if containers {
                    self.containers.blocks.entry(pos).or_insert(data);
                }
            } else if furnaces && let Some((pos, data)) = read_furnace_entity(tag, max_stack) {
                self.furnaces.blocks.entry(pos).or_insert(data);
            }
        }
    }

    /// [`Self::try_ensure_chunk_containers`], logging a failure; `true` when loaded.
    pub(super) fn ensure_chunk_containers(&mut self, chunk: (i32, i32)) -> bool {
        match self.try_ensure_chunk_containers(chunk) {
            Ok(()) => true,
            Err(error) => {
                crate::server::log::event(
                    "container_load_failed",
                    &[("cx", &chunk.0), ("cz", &chunk.1), ("error", &error)],
                );
                false
            }
        }
    }

    /// Replays recovered containers, furnaces and players from the journal.
    /// Fails, so the server does not start and the journal is kept, when a
    /// player file cannot be written or a chunk's contents cannot be read.
    pub(super) fn replay_container_edits(&mut self, edits: &[Edit]) -> Result<(), StorageError> {
        for edit in edits {
            if let Edit::Player { uuid, tag } = edit {
                self.source.files.write_player_file(uuid, tag)?;
                continue;
            }
            if let Edit::Set { pos, tag } = edit
                && let Some((_, sign)) = Sign::read(tag)
            {
                self.replay_sign(*pos, sign);
                continue;
            }
            if self.replay_furnace_edit(edit)? {
                continue;
            }
            if let Edit::Entity {
                uuid,
                chunk,
                saved_in,
                tag,
            } = edit
            {
                self.replay_entity(uuid, *chunk, *saved_in, tag.as_ref());
                continue;
            }
            let Some(pos) = edit.pos() else {
                continue;
            };
            let chunk = chunk_of_block(pos);
            if matches!(edit, Edit::Block(_)) && self.store.is_journal_only(chunk) {
                // A damaged chunk has nothing to read, and a block needs nothing
                // from it.
                continue;
            }
            self.try_ensure_chunk_containers(chunk)?;
            match edit {
                Edit::Set { pos, tag } => {
                    if let Some((_, data)) =
                        read_container_entity(tag, |item| self.items.max_stack(item))
                    {
                        self.containers.blocks.insert(*pos, data);
                        self.store.mark_dirty(pos.0, pos.2);
                    }
                }
                Edit::Remove { pos } => {
                    self.containers.blocks.remove(pos);
                    self.store.mark_dirty(pos.0, pos.2);
                }
                Edit::Block(_) | Edit::Player { .. } | Edit::Entity { .. } => {}
            }
        }
        Ok(())
    }

    /// Drops container state for chunks that `ChunkStore` just unloaded.
    pub(super) fn prune_unloaded_containers(&mut self) {
        let store = &self.store;
        self.containers
            .loaded_chunks
            .retain(|chunk| store.column(*chunk).is_some());
        self.containers
            .blocks
            .retain(|pos, _| store.column(chunk_of_block(*pos)).is_some());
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
        if !is_container_block(base, &self.block_tags) {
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
            let state = with_props(base, props, &[]);
            let (primary, secondary) = self.resolve_chest_halves(pos, &state);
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
        if !self.close_open_window(id, false) {
            self.put_held_back(id);
        }

        // Contents that could not be read stay unopened rather than empty.
        let readable = self.ensure_chunk_containers(chunk_of_block(open.primary))
            && open
                .secondary
                .is_none_or(|sec| self.ensure_chunk_containers(chunk_of_block(sec)));
        if !readable {
            return true;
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
        let Ok(open_pkt) = open_screen_packet(window_id, menu_id, title_key) else {
            return true;
        };
        player.open_window = Some(window);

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

    /// What knows which chests belong together.
    fn chest_halves(&self) -> placement::Chests<'_, impl Fn(BlockPos) -> Option<u32>> {
        placement::Chests {
            tables: &self.source.tables,
            tags: &self.block_tags,
            block_at: |(x, y, z)| self.store.block(x, y, z),
        }
    }

    /// The halves of the chest `state` at `pos`, the one with the first slots
    /// first.
    fn resolve_chest_halves(&self, pos: BlockPos, state: &str) -> (BlockPos, Option<BlockPos>) {
        match self.chest_halves().partner(pos, state) {
            Some(partner) if prop(split_state(state).1, "type") == Some("left") => {
                (partner, Some(pos))
            }
            partner => (pos, partner),
        }
    }

    /// Joins or splits the chest next to `pos`, where the block was just set
    /// from `previous` to `state`.
    pub(super) fn chest_block_changed(&mut self, pos: BlockPos, previous: u32, state: u32) {
        let name = |state| self.source.tables.state_name(state);
        let (Some(old), Some(new)) = (name(previous), name(state)) else {
            return;
        };
        // Most changes are of other blocks, such as flowing water.
        let is_chest = |name| is_chest_block(split_state(name).0, &self.block_tags);
        if !is_chest(old) && !is_chest(new) {
            return;
        }
        let beside = self.chest_halves().beside_changed(pos, old, new);
        if let Some((beside, state)) = beside {
            self.set_block(beside, state);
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
        blocks_chest_lid(name, &self.block_tags)
    }

    pub(super) fn container_viewer_count(&self, pos: (i32, i32, i32)) -> usize {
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

    pub(super) fn notify_container_viewers(
        &mut self,
        open: &OpenContainer,
        prev: usize,
        now: usize,
    ) {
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
        let pitch = CHEST_SOUND_PITCH_BASE + self.random.next_float() * CHEST_SOUND_PITCH_SPAN;
        // A double chest sounds from the middle of its two halves.
        let mut at = block_centre(open.primary);
        if let Some(other) = open.secondary {
            for (axis, far) in at.iter_mut().zip(block_centre(other)) {
                *axis = (*axis + far) / 2.0;
            }
        }
        self.play_sound_at(name, at, CHEST_SOUND_VOLUME, pitch, None);
    }

    pub(super) fn read_container_slots(&self, open: &OpenContainer) -> Vec<Option<ItemStack>> {
        let mut slots = Vec::with_capacity(open.chest_slots());
        for pos in std::iter::once(open.primary).chain(open.secondary) {
            match self.containers.blocks.get(&pos) {
                Some(data) => slots.extend(data.slots.iter().cloned()),
                None => slots.extend(std::iter::repeat_n(None, CONTAINER_SLOTS)),
            }
        }
        slots
    }

    pub(super) fn click_container_window(
        &mut self,
        id: ConnectionId,
        packet: ClickPacket,
        open: OpenContainer,
    ) {
        let chest_size = open.chest_slots();
        let block_slots = self.read_container_slots(&open);
        let layout = Layout::Chest(chest_size);
        let reserved: Vec<usize> = (0..chest_size)
            .filter(|slot| {
                open.slot_to_block(*slot).is_some_and(|(pos, local)| {
                    let data = self.containers.blocks.get(&pos);
                    data.is_some_and(|data| data.is_reserved(local))
                })
            })
            .collect();
        let Some(BlockWindowClick {
            before,
            after,
            thrown,
        }) = self.click_block_window(id, &packet, layout, block_slots, &reserved, None)
        else {
            return;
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
            self.note_container_change(bpos, Some(id));
        }

        // Sync the clicking player.
        self.sync_clicked_open_window(id, &packet, &before, &after);

        // Sync every OTHER viewer watching an overlapping container block.
        if !changed_container_slots.is_empty() {
            for (&other_id, other) in &mut self.players {
                if other_id == id {
                    continue;
                }
                let Some(win) = &mut other.open_window else {
                    continue;
                };
                let OpenKind::Container(other_open) = &win.kind else {
                    continue;
                };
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

    pub(super) fn container_block_intact(&self, open: &OpenContainer) -> bool {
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
        if !is_container_block(base, &self.block_tags) {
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
        self.ensure_chunk_containers(chunk_of_block(pos));
        if let Some(data) = self.containers.blocks.remove(&pos) {
            self.note_container_change(pos, None);
            for stack in data.slots.into_iter().flatten() {
                self.spawn_item(stack, pos);
            }
        }
    }
}

#[cfg(test)]
mod tests;
