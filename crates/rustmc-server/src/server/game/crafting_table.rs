//! Crafting table window: opening `minecraft:crafting_table`, clicking the 3x3
//! crafting grid through the shared `apply_crafting_click` engine, and
//! returning items on close, death, disconnect, break, or walking out of range.
//!
//! Why: 3x3 crafting shares every rule of 2x2 crafting (`crafting::apply_crafting_click`
//! and `world::container::Window`) except its slot layout and ephemeral per-open
//! 9-slot grid.
//! Done: `Open Screen` (`minecraft:crafting`, `container.crafting`), initial
//! `Set Container Content` (46 slots + cursor), all 7 click modes and 3x3
//! recipe matching + remainders via `apply_crafting_click`, off-hand sync, and
//! returning cursor + grid items in official order on close/death/leave/break/
//! distance auto-close.
//! Not done: progressive per-player recipe unlocking (all crafting recipes are
//! sent unlocked in `recipe_book.rs`).
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Open Screen, Click
//! Container, Close Container), `Java Edition protocol/Inventory` (Crafting
//! Table slot numbers 0..=45); menu id, title bytes, shift-click routing into
//! the 3x3 grid first, close return order, and auto-close distance were
//! measured against the official Java 26.3 server (`docs/PROVENANCE.md`).

use super::Game;
use super::clicks::ClickPacket;
use super::crafting::{CraftingGrid, apply_crafting_click};
use super::use_block::split_state;
use super::windows::{
    OpenKind, OpenWindow, PLAYER_OFF_HAND_WINDOW_SLOT, container_content_packet, open_screen_packet,
};
use crate::item::ItemStack;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::world::container::{Facts, Layout, PLAYER_STORAGE, Window};
use crate::world::inventory::OFF_HAND_SLOT;

/// Block identifier of a crafting table.
pub(super) const CRAFTING_TABLE_BLOCK: &str = "minecraft:crafting_table";
/// Menu registry identifier for the 3x3 crafting screen.
const CRAFTING_MENU_TYPE: &str = "minecraft:crafting";
/// Translation key sent as the crafting table screen title.
const CRAFTING_TITLE_KEY: &str = "container.crafting";
/// Number of input slots in the 3x3 crafting grid.
pub(super) const TABLE_GRID_SLOTS: usize = 9;
/// First slot of the player storage inside the crafting table window.
const TABLE_STORAGE_START: usize = 1 + TABLE_GRID_SLOTS;

/// Per-player ephemeral state of an open crafting table screen.
#[derive(Debug, Clone)]
pub(super) struct OpenCraftingTable {
    pub pos: (i32, i32, i32),
    pub output: Option<ItemStack>,
    pub grid: [Option<ItemStack>; TABLE_GRID_SLOTS],
}

impl OpenCraftingTable {
    pub(super) fn new(pos: (i32, i32, i32)) -> Self {
        Self {
            pos,
            output: None,
            grid: std::array::from_fn(|_| None),
        }
    }

    /// Output slot `0` followed by the 9 crafting grid slots `1..=9`.
    pub(super) fn top_slots(&self) -> Vec<Option<ItemStack>> {
        let mut slots = Vec::with_capacity(TABLE_STORAGE_START);
        slots.push(self.output.clone());
        slots.extend(self.grid.iter().cloned());
        slots
    }
}

impl Game {
    /// Whether `pos` currently holds a crafting table block.
    pub(super) fn is_crafting_table_at(&self, pos: (i32, i32, i32)) -> bool {
        self.store
            .block(pos.0, pos.1, pos.2)
            .and_then(|st| self.source.tables.state_name(st))
            .is_some_and(|name| split_state(name).0 == CRAFTING_TABLE_BLOCK)
    }

    /// Opens a crafting table window if `base` is `minecraft:crafting_table`.
    pub(super) fn try_open_crafting_table(
        &mut self,
        id: ConnectionId,
        pos: (i32, i32, i32),
        sequence: u32,
        base: &str,
    ) -> bool {
        if base != CRAFTING_TABLE_BLOCK {
            return false;
        }
        let Some(menu_id) = self.ids.menu_id(CRAFTING_MENU_TYPE) else {
            return false;
        };

        // Close any previously open screen or return 2x2 grid/cursor cleanly.
        if !self.close_open_window(id, false) {
            self.put_held_back(id);
        }

        let table = OpenCraftingTable::new(pos);
        let mut slots = table.top_slots();
        let Some(player) = self.players.get_mut(&id) else {
            return true;
        };
        let window_id = player.next_open_window_id();
        let mut window = OpenWindow {
            window_id,
            state_id: 0,
            kind: OpenKind::CraftingTable(Box::new(table)),
        };
        let state_id = window.next_state();
        slots.extend(player.read_player_storage());
        let cursor = player.held.cursor.clone();
        let Ok(open_pkt) = open_screen_packet(window_id, menu_id, CRAFTING_TITLE_KEY) else {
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
        true
    }

    /// Applies one `Click Container` packet inside an open crafting table window.
    pub(super) fn click_crafting_table_window(&mut self, id: ConnectionId, packet: ClickPacket) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        if player.game_mode == GameMode::Spectator {
            self.resync_open_window(id);
            return;
        }
        let Some(OpenWindow {
            kind: OpenKind::CraftingTable(table),
            ..
        }) = &player.open_window
        else {
            return;
        };
        let mut before = table.top_slots();
        before.extend(player.read_player_storage());
        let before_off_hand = player.inventory.get_slot(OFF_HAND_SLOT).cloned();

        let (after, after_off_hand, thrown) = {
            let Some(player) = self.players.get_mut(&id) else {
                return;
            };
            let items = &self.items;
            let worn = |item: &str| items.worn(item).map(|w| w.slot);
            let mut window = Window {
                layout: Layout::CraftingTable,
                slots: before.clone(),
                hidden_off_hand: before_off_hand.clone(),
                cursor: player.held.cursor.take(),
                facts: Facts {
                    worn: &worn,
                    creative: player.game_mode == GameMode::Creative,
                    furnace: None,
                },
                thrown: Vec::new(),
            };
            apply_crafting_click(
                &mut window,
                packet.click,
                &mut player.held.drag,
                CraftingGrid::TABLE_3X3,
                self.recipes.as_ref(),
                items,
            );
            player.held.cursor = window.cursor;
            (window.slots, window.hidden_off_hand, window.thrown)
        };

        let off_hand_changed = before_off_hand != after_off_hand;
        if let Some(player) = self.players.get_mut(&id) {
            if let Some(OpenWindow {
                kind: OpenKind::CraftingTable(table),
                ..
            }) = &mut player.open_window
            {
                table.output = after[0].clone();
                for (i, slot) in table.grid.iter_mut().enumerate() {
                    *slot = after[1 + i].clone();
                }
            }
            for offset in 0..PLAYER_STORAGE {
                let slot = TABLE_STORAGE_START + offset;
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

        self.sync_clicked_open_window(id, &packet, &before, &after);

        for stack in thrown {
            self.throw(id, stack);
        }
    }
}
