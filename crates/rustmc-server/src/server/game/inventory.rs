//! Keeping each client's view of its own inventory in step with the server.
//!
//! Why: the server owns every inventory; a client only sees what it is told.
//! Done: the whole inventory and the selected slot after joining and
//! respawning, and single slots after a change. Clicks are handled in `clicks`,
//! other windows in `windows`.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Set Container
//! Content, Set Container Slot, Set Held Item) and `Java Edition
//! protocol/Inventory`; the official 26.3 server sends Set Held Item and the
//! whole window while a player joins.

use super::{Game, Player};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::world::inventory::{ALL_SLOTS, PlayerInventory};

/// Player inventory window id.
pub const PLAYER_WINDOW: u32 = 0;
/// State ids count up and start again after 15 bits.
pub(super) const WINDOW_STATES: u32 = 1 << 15;

/// Appends a slot; a stack that cannot be encoded shows as empty.
pub(super) fn put_slot(
    stack: Option<&ItemStack>,
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
    body: &mut Vec<u8>,
) {
    let start = body.len();
    if encode_slot(&stack.cloned(), ids, dynamic, body).is_err() {
        body.truncate(start);
        put_varint(0, body);
    }
}

impl Game {
    /// Sends a player their whole inventory and selected slot.
    pub(super) fn send_inventory(&mut self, id: ConnectionId) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let mut held = Vec::new();
        put_varint(u32::from(player.inventory.held_slot()), &mut held);
        player.handle.send(Outgoing::Packet(Packet {
            id: clientbound::SET_HELD_SLOT,
            body: held,
        }));
        player.send_window(&self.ids, &self.dynamic_ids);
    }
}

impl Player {
    /// The contents of every slot, to compare with after a change.
    pub(super) fn slots(&self) -> Vec<Option<ItemStack>> {
        self.inventory.all_slots().cloned().collect()
    }

    /// Sends Set Container Slot for every slot that differs from `before`.
    pub(super) fn sync_changed_slots(
        &mut self,
        before: &[Option<ItemStack>],
        ids: &ProtocolIds,
        dynamic: &DynamicRegistryIds,
    ) {
        for (index, (now, before)) in ALL_SLOTS.zip(self.slots().iter().zip(before)) {
            if now != before
                && let Some(window_slot) = PlayerInventory::index_to_window_slot(index)
            {
                self.send_window_slot(window_slot, now.as_ref(), ids, dynamic);
            }
        }
    }

    /// Set Container Content for the player inventory window, with the grid
    /// and the stack on the cursor.
    fn send_window(&mut self, ids: &ProtocolIds, dynamic: &DynamicRegistryIds) {
        let mut body = Vec::new();
        put_varint(PLAYER_WINDOW, &mut body);
        put_varint(self.next_window_state(), &mut body);
        let slots = self.window_slots();
        put_varint(slots.len() as u32, &mut body);
        for stack in slots.iter().chain([&self.held.cursor]) {
            put_slot(stack.as_ref(), ids, dynamic, &mut body);
        }
        self.handle.send(Outgoing::Packet(Packet {
            id: clientbound::CONTAINER_SET_CONTENT,
            body,
        }));
    }

    /// The number that marks the next change of the window; the client sends
    /// the last one it saw with each click.
    fn next_window_state(&mut self) -> u32 {
        self.window_state = (self.window_state + 1) % WINDOW_STATES;
        self.window_state
    }

    /// Set Container Slot for the player inventory window.
    pub(super) fn send_window_slot(
        &mut self,
        window_slot: i16,
        stack: Option<&ItemStack>,
        ids: &ProtocolIds,
        dynamic: &DynamicRegistryIds,
    ) {
        let mut body = Vec::new();
        put_varint(PLAYER_WINDOW, &mut body);
        put_varint(self.next_window_state(), &mut body);
        body.extend(window_slot.to_be_bytes());
        put_slot(stack, ids, dynamic, &mut body);
        self.handle.send(Outgoing::Packet(Packet {
            id: clientbound::CONTAINER_SET_SLOT,
            body,
        }));
    }
}
