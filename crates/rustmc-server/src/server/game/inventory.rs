//! Keeping each client's view of its own inventory in step with the server.
//!
//! Why: the server owns every inventory; a client only sees what it is told.
//! Done: the whole inventory and the selected slot after joining and
//! respawning, and single slots after a change.
//! Not done: moving items by clicking in the inventory window.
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
use crate::world::inventory::{ALL_SLOTS, PlayerInventory, WINDOW_PLAYER_SLOTS};

/// Player inventory window id.
pub const PLAYER_WINDOW: u32 = 0;

/// Appends a slot; a stack that cannot be encoded shows as empty.
fn put_slot(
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

/// Set Container Content for the player inventory window, with nothing held
/// by the cursor.
fn content(inventory: &PlayerInventory, ids: &ProtocolIds, dynamic: &DynamicRegistryIds) -> Packet {
    let mut body = Vec::new();
    put_varint(PLAYER_WINDOW, &mut body);
    put_varint(inventory.revision() as u32, &mut body);
    put_varint(WINDOW_PLAYER_SLOTS.count() as u32, &mut body);
    for window_slot in WINDOW_PLAYER_SLOTS {
        put_slot(
            inventory.get_window_slot(window_slot),
            ids,
            dynamic,
            &mut body,
        );
    }
    put_slot(None, ids, dynamic, &mut body);
    Packet {
        id: clientbound::CONTAINER_SET_CONTENT,
        body,
    }
}

impl Game {
    /// Sends a player their whole inventory and selected slot.
    pub(super) fn send_inventory(&self, id: ConnectionId) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let mut held = Vec::new();
        put_varint(u32::from(player.inventory.held_slot()), &mut held);
        player.handle.send(Outgoing::Packet(Packet {
            id: clientbound::SET_HELD_SLOT,
            body: held,
        }));
        player.handle.send(Outgoing::Packet(content(
            &player.inventory,
            &self.ids,
            &self.dynamic_ids,
        )));
    }
}

impl Player {
    /// The contents of every slot, to compare with after a change.
    pub(super) fn slots(&self) -> Vec<Option<ItemStack>> {
        self.inventory.all_slots().cloned().collect()
    }

    /// Sends Set Container Slot for every slot that differs from `before`.
    pub(super) fn sync_changed_slots(
        &self,
        before: &[Option<ItemStack>],
        ids: &ProtocolIds,
        dynamic: &DynamicRegistryIds,
    ) {
        let slots = ALL_SLOTS.zip(self.inventory.all_slots()).zip(before);
        for ((index, now), before) in slots {
            let Some(window_slot) = PlayerInventory::index_to_window_slot(index) else {
                continue;
            };
            if now == before {
                continue;
            }
            let mut body = Vec::new();
            put_varint(PLAYER_WINDOW, &mut body);
            put_varint(self.inventory.revision() as u32, &mut body);
            body.extend(window_slot.to_be_bytes());
            put_slot(now.as_ref(), ids, dynamic, &mut body);
            self.handle.send(Outgoing::Packet(Packet {
                id: clientbound::CONTAINER_SET_SLOT,
                body,
            }));
        }
    }
}
