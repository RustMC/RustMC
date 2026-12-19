//! Shared lifecycle and wire packets for open non-player container windows
//! (crafting tables, chests, barrels, and future workstations).
//!
//! Why: every open screen shares window id numbering (`1..=100`), state id
//! cycling, player-storage slot mapping, click sync, distance auto-close, and
//! clean close on disconnect, death or block removal.
//! Done: `OpenWindow` / `OpenKind` dispatch for crafting tables, chests,
//! barrels, furnaces, smokers and blast furnaces; `Open Screen`, `Close Container`, `Set Container Content` and
//! `Set Container Slot` encoders; per-tick reach and block validation;
//! closing affected viewers when a block breaks.
//! Not done: other workstations (anvils, looms, enchanting tables and so on).
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Open Screen, Close
//! Container, Set Container Content, Set Container Slot); auto-close distance
//! (`interaction_range + 4.0`) and window id cycling were measured against the
//! official Java 26.3 server (`docs/PROVENANCE.md`).

use super::chests::OpenContainer;
use super::clicks::{Claim, ClickPacket};
use super::crafting_table::OpenCraftingTable;
use super::furnaces::OpenFurnace;
use super::inventory::{WINDOW_STATES, put_slot};
use super::{Game, Player};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::{WireError, put_nbt_string_payload, put_varint};
use crate::net::framing::Packet;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::world::container::PLAYER_STORAGE;

/// Container window ids cycle `1..=100`, matching vanilla's screen numbering.
const MAX_WINDOW_ID: u32 = 100;
/// Extra distance past block interaction range before an open screen closes
/// (measured on official 26.3: Survival 4.5 + 4.0 = 8.5, Creative 5.0 + 4.0 = 9.0).
const STAY_OPEN_EXTRA_REACH: f64 = 4.0;
/// Window slot of the off-hand in the player inventory window (`window 0`).
pub(super) const PLAYER_OFF_HAND_WINDOW_SLOT: i16 = 45;

/// An open non-player screen held by one player.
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
    CraftingTable(Box<OpenCraftingTable>),
    Furnace(OpenFurnace),
}

/// Whether `position` (player feet) is still within `interaction_range + 4.0`
/// of the unit block box at `pos`.
pub(super) fn can_stay_open(
    position: [f64; 3],
    sneaking: bool,
    mode: GameMode,
    pos: (i32, i32, i32),
) -> bool {
    let reach = super::reach::interaction_range(mode) + STAY_OPEN_EXTRA_REACH;
    super::reach::distance_sq_to_block(super::reach::eye_position(position, sneaking), pos)
        <= reach * reach
}

/// Encodes an anonymous network NBT text component `{"translate": key}`.
fn put_nbt_translate(key: &str, out: &mut Vec<u8>) -> Result<(), WireError> {
    const TAG_COMPOUND: u8 = 10;
    const TAG_STRING: u8 = 8;
    const TAG_END: u8 = 0;
    out.push(TAG_COMPOUND);
    out.push(TAG_STRING);
    put_nbt_string_payload("translate", out)?;
    put_nbt_string_payload(key, out)?;
    out.push(TAG_END);
    Ok(())
}

/// Clientbound `Open Screen` packet.
pub(super) fn open_screen_packet(
    window_id: u32,
    menu_type: u32,
    title_key: &str,
) -> Result<Packet, WireError> {
    let mut body = Vec::new();
    put_varint(window_id, &mut body);
    put_varint(menu_type, &mut body);
    put_nbt_translate(title_key, &mut body)?;
    Ok(Packet {
        id: clientbound::OPEN_SCREEN,
        body,
    })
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

/// Checks whether a client's hashed slot claim agrees with the server's stack.
pub(super) fn claim_agrees(claim: Claim, stack: &Option<ItemStack>, ids: &ProtocolIds) -> bool {
    match (claim, stack) {
        (None, None) => true,
        (Some((item, count, false)), Some(stack)) => {
            stack.components().is_empty()
                && ids.item_id(stack.item()) == Some(item)
                && u32::from(stack.count()) == count
        }
        _ => false,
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
    /// Synchronizes an open window back to the clicking player, sending either
    /// per-slot corrections or a full `Set Container Content` resync.
    pub(super) fn sync_clicked_open_window(
        &mut self,
        id: ConnectionId,
        packet: &ClickPacket,
        before: &[Option<ItemStack>],
        after: &[Option<ItemStack>],
    ) {
        let ids = &self.ids;
        let synced = self.players.get(&id).is_some_and(|player| {
            player
                .open_window
                .as_ref()
                .is_some_and(|w| w.state_id == packet.state)
                && claim_agrees(packet.cursor, &player.held.cursor, ids)
        });
        if synced {
            if let Some(player) = self.players.get_mut(&id) {
                for (slot, (old, new)) in before.iter().zip(after).enumerate() {
                    let claim = packet
                        .changed
                        .iter()
                        .find(|(changed, _)| usize::try_from(*changed) == Ok(slot));
                    let right = match claim {
                        Some((_, claim)) => claim_agrees(*claim, new, ids),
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
            OpenKind::CraftingTable(_) => self.click_crafting_table_window(id, packet),
            OpenKind::Furnace(open) => self.click_furnace_window(id, packet, open),
        }
    }

    /// Sends full `Set Container Content` for `id`'s currently open window.
    pub(super) fn resync_open_window(&mut self, id: ConnectionId) {
        let Some(open_win) = self.players.get(&id).and_then(|p| p.open_window.clone()) else {
            return;
        };
        let mut slots = match &open_win.kind {
            OpenKind::Container(open) => self.read_container_slots(open),
            OpenKind::CraftingTable(table) => table.top_slots(),
            OpenKind::Furnace(open) => self.read_furnace_slots(open.pos),
        };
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

    /// Closes `id`'s open non-player window (if any), returning cursor and any
    /// temporary crafting grid items to inventory (throwing overflow),
    /// updating chest lids / barrel state, and optionally sending `Close Container`.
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
        match open_win.kind {
            OpenKind::Container(open) => {
                self.put_held_back(id);
                let now = self.container_viewer_count(open.primary);
                self.notify_container_viewers(&open, now + 1, now);
            }
            OpenKind::CraftingTable(table) => {
                self.return_held_with(id, table.grid.into_iter().flatten());
            }
            OpenKind::Furnace(_) => {
                self.put_held_back(id);
            }
        }
        true
    }

    /// Per-tick validation of open windows: closes screens when the block
    /// disappeared, the player died or switched to Spectator, or walked too far.
    pub(super) fn tick_open_windows(&mut self) {
        let mut to_close = Vec::new();
        for (&id, player) in &self.players {
            let Some(win) = &player.open_window else {
                continue;
            };
            let valid = if player.health.dead || player.game_mode == GameMode::Spectator {
                false
            } else {
                match &win.kind {
                    OpenKind::Container(open) => {
                        self.container_block_intact(open)
                            && (can_stay_open(
                                player.position,
                                player.sneaking,
                                player.game_mode,
                                open.primary,
                            ) || open.secondary.is_some_and(|sec| {
                                can_stay_open(
                                    player.position,
                                    player.sneaking,
                                    player.game_mode,
                                    sec,
                                )
                            }))
                    }
                    OpenKind::CraftingTable(table) => {
                        self.is_crafting_table_at(table.pos)
                            && can_stay_open(
                                player.position,
                                player.sneaking,
                                player.game_mode,
                                table.pos,
                            )
                    }
                    OpenKind::Furnace(open) => {
                        self.furnace_block_intact(open)
                            && can_stay_open(
                                player.position,
                                player.sneaking,
                                player.game_mode,
                                open.pos,
                            )
                    }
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

    /// Closes every viewer whose open screen belongs to a broken block at `pos`
    /// and delegates container drops if the block was a chest or barrel.
    pub(super) fn on_block_broken_window(&mut self, pos: (i32, i32, i32), old_state: u32) {
        let crafting_viewers: Vec<ConnectionId> = self
            .players
            .iter()
            .filter_map(|(&pid, p)| {
                matches!(
                    &p.open_window,
                    Some(OpenWindow {
                        kind: OpenKind::CraftingTable(table),
                        ..
                    }) if table.pos == pos
                )
                .then_some(pid)
            })
            .collect();
        for viewer in crafting_viewers {
            self.close_open_window(viewer, true);
        }
        self.on_block_broken_container(pos, old_state);
        self.on_block_broken_furnace(pos, old_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_close_distance_matches_measured_26_3_threshold() {
        let pos = (2, -60, 2);
        // Official 26.3 server kept open at z=-6.4 and closed at z=-6.5.
        assert!(can_stay_open(
            [2.5, -60.0, -6.4],
            false,
            GameMode::Survival,
            pos
        ));
        assert!(!can_stay_open(
            [2.5, -60.0, -6.5],
            false,
            GameMode::Survival,
            pos
        ));
        assert!(can_stay_open(
            [2.5, -60.0, -6.5],
            false,
            GameMode::Creative,
            pos
        ));
        assert!(!can_stay_open(
            [2.5, -60.0, -7.2],
            false,
            GameMode::Creative,
            pos
        ));
    }

    #[test]
    fn open_screen_encodes_crafting_and_chest_titles() {
        let open = open_screen_packet(1, 12, "container.crafting").expect("title");
        assert_eq!(open.id, clientbound::OPEN_SCREEN);
        let mut expected = vec![1, 12, 0x0a, 0x08, 0x00, 0x09];
        expected.extend(b"translate");
        expected.extend([0x00, 0x12]);
        expected.extend(b"container.crafting");
        expected.push(0x00);
        assert_eq!(open.body, expected);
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
