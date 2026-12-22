//! Clicks in inventory windows, and the keys that move items without one.
//!
//! Why: the client shows a move at once and asks; the server repeats it on
//! its own state and corrects whatever the client got wrong.
//! Done: Click Container for the player inventory with every click mode,
//! 2x2 crafting output and ingredient consumption, returning the grid and the
//! cursor when the window closes, the drop keys, the off-hand key, and putting
//! armor on by using it; the part of a chest or furnace window click that is
//! the same for both (running it and applying the player's side).
//! TODO: equip sounds.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Click Container,
//! Close Container, Use Item, Player Action) and `Java Edition protocol/Slot
//! data` (hashed slots). The official server was used to check the results of
//! clicks and the speed of thrown items (docs/PROVENANCE.md).

use super::crafting::{CraftingGrid, OUTPUT_SLOT, apply_crafting_click};
use super::inventory::PLAYER_WINDOW;
use super::windows::PLAYER_OFF_HAND_WINDOW_SLOT;
use super::{Game, Player, reason};
use crate::item::ItemStack;
use crate::java_wire::{read_i16_be, read_varint};
use crate::recipes::FurnaceKind;
use crate::recipes::Recipes;
use crate::server::connection::ConnectionId;
use crate::server::items::ItemTable;
use crate::server::join::GameMode;
use crate::world::container::{
    Click, Drag, EquipmentSlot, Facts, FurnaceFacts, Layout, PLAYER_STORAGE, Window,
};
use crate::world::inventory::{
    CHEST_SLOT, FEET_SLOT, HEAD_SLOT, LEGS_SLOT, OFF_HAND_SLOT, PlayerInventory,
    WINDOW_GRID as GRID,
};

/// Most changed slots a click may list (the protocol's limit).
const MAX_CHANGED_SLOTS: u32 = 128;
/// Most components a hashed slot may list; RustMC policy, far above the
/// number of component types.
const MAX_COMPONENTS: u32 = 256;

/// What a player has in an open window besides their inventory.
#[derive(Debug, Default)]
pub(super) struct Held {
    pub cursor: Option<ItemStack>,
    pub output: Option<ItemStack>,
    pub grid: [Option<ItemStack>; GRID.end - GRID.start],
    pub drag: Drag,
}

/// What the client believes a slot holds: item id and count, and whether it
/// has changed components, which are only sent as checksums.
pub(super) type Claim = Option<(u32, u32, bool)>;

/// The fields of Click Container.
pub(super) struct ClickPacket {
    pub window: u32,
    pub state: u32,
    pub click: Click,
    pub changed: Vec<(i16, Claim)>,
    pub cursor: Claim,
}

/// Reads fields off the front of a packet body.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn varint(&mut self) -> Option<u32> {
        let (value, n) = read_varint(self.0).ok()??;
        self.0 = &self.0[n..];
        Some(value)
    }

    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    fn short(&mut self) -> Option<i16> {
        let (value, rest) = read_i16_be(self.0).ok()?;
        self.0 = rest;
        Some(value)
    }

    /// A hashed slot.
    fn claim(&mut self) -> Option<Claim> {
        const CHECKSUM_BYTES: usize = 4;
        match self.byte()? {
            0 => return Some(None),
            1 => {}
            _ => return None,
        }
        let (item, count) = (self.varint()?, self.varint()?);
        let added = self.varint().filter(|n| *n <= MAX_COMPONENTS)?;
        for _ in 0..added {
            self.varint()?;
            self.0 = self.0.get(CHECKSUM_BYTES..)?;
        }
        let removed = self.varint().filter(|n| *n <= MAX_COMPONENTS)?;
        for _ in 0..removed {
            self.varint()?;
        }
        Some(Some((item, count, added + removed > 0)))
    }
}

fn read_click(body: &[u8]) -> Option<ClickPacket> {
    let mut fields = Fields(body);
    let (window, state) = (fields.varint()?, fields.varint()?);
    let click = Click {
        slot: fields.short()?,
        button: fields.byte()? as i8,
        mode: fields.varint()?,
    };
    let count = fields.varint().filter(|n| *n <= MAX_CHANGED_SLOTS)?;
    let changed = (0..count)
        .map(|_| Some((fields.short()?, fields.claim()?)))
        .collect::<Option<_>>()?;
    let cursor = fields.claim()?;
    fields.0.is_empty().then_some(ClickPacket {
        window,
        state,
        click,
        changed,
        cursor,
    })
}

impl Player {
    /// The player inventory window as a list of slots.
    pub(super) fn window_slots(&self) -> Vec<Option<ItemStack>> {
        (0..Layout::Player.len())
            .map(|slot| {
                if slot == OUTPUT_SLOT {
                    self.held.output.clone()
                } else if GRID.contains(&slot) {
                    self.held.grid[slot - GRID.start].clone()
                } else {
                    self.inventory.get_window_slot(slot as i16).cloned()
                }
            })
            .collect()
    }

    fn store_window_slot(&mut self, slot: usize, stack: Option<ItemStack>) {
        if slot == OUTPUT_SLOT {
            self.held.output = stack;
        } else if GRID.contains(&slot) {
            self.held.grid[slot - GRID.start] = stack;
        } else if let Some(index) = PlayerInventory::window_slot_to_index(slot as i16) {
            // The index comes from the window, so it always exists.
            let _ = self.inventory.set_slot(index, stack);
        }
    }

    /// Applies a click and returns the slots before and after it, with the
    /// stacks it threw.
    fn apply_click(
        &mut self,
        click: Click,
        recipes: Option<&Recipes>,
        items: &ItemTable,
    ) -> Clicked {
        let before = self.window_slots();
        let worn = |item: &str| items.worn(item).map(|worn| worn.slot);
        let mut window = Window {
            layout: Layout::Player,
            slots: before.clone(),
            hidden_off_hand: None,
            cursor: self.held.cursor.take(),
            facts: Facts {
                worn: &worn,
                creative: self.game_mode == GameMode::Creative,
                reserved: &[],
                furnace: None,
            },
            thrown: Vec::new(),
        };
        apply_crafting_click(
            &mut window,
            click,
            &mut self.held.drag,
            CraftingGrid::PLAYER_2X2,
            recipes,
            items,
        );
        let Window {
            slots,
            cursor,
            thrown,
            ..
        } = window;
        self.held.cursor = cursor;
        for (slot, (old, new)) in before.iter().zip(&slots).enumerate() {
            if old != new {
                self.store_window_slot(slot, new.clone());
            }
        }
        Clicked {
            before,
            after: slots,
            thrown,
        }
    }
}

struct Clicked {
    before: Vec<Option<ItemStack>>,
    after: Vec<Option<ItemStack>>,
    thrown: Vec<ItemStack>,
}

impl Game {
    /// Click Container.
    pub(super) fn container_click(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let packet = read_click(body).ok_or(reason::BAD_PACKET)?;
        if packet.window != PLAYER_WINDOW {
            self.click_open_window(id, packet);
            return Ok(());
        }
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        if player.health.dead {
            return Ok(());
        }
        // Only the open window takes clicks; while a chest or another window
        // is open, the inventory window is not it.
        if player.open_window.is_some() {
            self.resync_open_window(id);
            return Ok(());
        }
        if player.game_mode == GameMode::Spectator {
            self.send_inventory(id);
            return Ok(());
        }
        let clicked = player.apply_click(packet.click, self.recipes.as_ref(), &self.items);
        let ids = &self.ids;
        let agrees = |claim: Claim, stack: &Option<ItemStack>| match (claim, stack) {
            (None, None) => true,
            // Checksums of components are not compared: such slots are sent.
            (Some((item, count, false)), Some(stack)) => {
                stack.components().is_empty()
                    && ids.item_id(stack.item()) == Some(item)
                    && u32::from(stack.count()) == count
            }
            _ => false,
        };
        let synced =
            packet.state == player.window_state && agrees(packet.cursor, &player.held.cursor);
        if synced {
            for (slot, (before, after)) in clicked.before.iter().zip(&clicked.after).enumerate() {
                let claim = packet
                    .changed
                    .iter()
                    .find(|(changed, _)| usize::try_from(*changed) == Ok(slot));
                let right = match claim {
                    Some((_, claim)) => agrees(*claim, after),
                    None => before == after,
                };
                if !right {
                    player.send_window_slot(slot as i16, after.as_ref(), ids, &self.dynamic_ids);
                }
            }
        } else {
            self.send_inventory(id);
        }
        for stack in clicked.thrown {
            self.throw(id, stack);
        }
        Ok(())
    }

    /// Close Container: closes any open chest/barrel or returns the player
    /// crafting grid and cursor back to the inventory.
    pub(super) fn container_close(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let mut fields = Fields(body);
        if fields.varint().is_none() || !fields.0.is_empty() {
            return Err(reason::BAD_PACKET);
        }
        if !self.close_open_window(id, false) {
            self.put_held_back(id);
        }
        Ok(())
    }

    /// Empties the grid and the cursor into the inventory; what does not fit
    /// is thrown.
    pub(super) fn put_held_back(&mut self, id: ConnectionId) {
        self.return_held_with(id, std::iter::empty());
    }

    /// Empties the cursor, any 2x2 grid items, and `extra` (such as a 3x3
    /// crafting table grid) into the player's inventory in order; what does
    /// not fit is thrown.
    pub(super) fn return_held_with(
        &mut self,
        id: ConnectionId,
        extra: impl IntoIterator<Item = ItemStack>,
    ) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let held = std::mem::take(&mut player.held);
        let stacks: Vec<ItemStack> = held
            .cursor
            .into_iter()
            .chain(held.grid.into_iter().flatten())
            .chain(extra)
            .collect();
        if stacks.is_empty() {
            return;
        }
        let before = player.slots();
        let mut thrown = Vec::new();
        for stack in stacks {
            let left = match player.inventory.return_item(stack.clone()) {
                Ok(left) => left,
                Err(_) => stack.count(),
            };
            if let Ok((rest, _)) = stack.split(left) {
                thrown.push(rest);
            }
        }
        player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
        self.send_inventory(id);
        for stack in thrown {
            self.throw(id, stack);
        }
    }

    /// The drop key: one held item, or the whole stack.
    pub(super) fn drop_held(&mut self, id: ConnectionId, whole: bool) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if player.game_mode == GameMode::Spectator || player.health.dead {
            return;
        }
        let held = player.inventory.held_item().map_or(0, ItemStack::count);
        let count = if whole { held } else { held.min(1) };
        // The client already took the item away; nothing needs to be sent.
        if let Ok(stack) = player.inventory.consume_held(count) {
            self.throw(id, stack);
        }
    }

    /// The off-hand key: swaps what both hands hold.
    pub(super) fn swap_hands(&mut self, id: ConnectionId) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if player.game_mode == GameMode::Spectator || player.health.dead {
            return;
        }
        let before = player.slots();
        let held = player.inventory.held_slot();
        if player.inventory.swap_slots(held, OFF_HAND_SLOT).is_ok() {
            player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
            player.last_equipment.swap(0, 1);
            let entity_id = player.entity_id;
            self.broadcast_swap_hands(id, entity_id);
        }
    }

    /// Use Item: armor in the hand is put on, and what was worn comes into
    /// the hand. In Creative the item also stays in the hand.
    pub(super) fn use_item(&mut self, id: ConnectionId, body: &[u8]) -> Result<(), &'static str> {
        const ROTATION_BYTES: usize = 8;
        let mut fields = Fields(body);
        let (Some(hand @ 0..=1), Some(sequence)) = (fields.varint(), fields.varint()) else {
            return Err(reason::BAD_PACKET);
        };
        if fields.0.len() != ROTATION_BYTES {
            return Err(reason::BAD_PACKET);
        }
        let yaw = f32::from_be_bytes([fields.0[0], fields.0[1], fields.0[2], fields.0[3]]);
        let pitch = f32::from_be_bytes([fields.0[4], fields.0[5], fields.0[6], fields.0[7]]);
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        player.acknowledge(sequence);
        if player.game_mode == GameMode::Spectator || player.health.dead {
            return Ok(());
        }
        let slot = match hand {
            0 => player.inventory.held_slot(),
            _ => OFF_HAND_SLOT,
        };
        if self.use_bucket(id, slot, yaw, pitch) {
            return Ok(());
        }
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        let Some(stack) = player.inventory.get_slot(slot).cloned() else {
            return Ok(());
        };
        let Some(worn) = self.items.worn(stack.item()).filter(|worn| worn.by_use) else {
            let _ = self.try_start_consuming(id, hand as u8, slot, &stack);
            return Ok(());
        };
        let place = match worn.slot {
            EquipmentSlot::Head => HEAD_SLOT,
            EquipmentSlot::Chest => CHEST_SLOT,
            EquipmentSlot::Legs => LEGS_SLOT,
            EquipmentSlot::Feet => FEET_SLOT,
            EquipmentSlot::OffHand => OFF_HAND_SLOT,
        };
        let creative = player.game_mode == GameMode::Creative;
        let old = player.inventory.get_slot(place).cloned();
        let bound = old.as_ref().is_some_and(ItemStack::is_bound) && !creative;
        // Wearing the same item again changes nothing.
        if place == slot || bound || old.as_ref().is_some_and(|old| old.can_stack_with(&stack)) {
            return Ok(());
        }
        let before = player.slots();
        let Ok((one, rest)) = stack.clone().split(1) else {
            return Ok(());
        };
        let hand = match (creative, rest, old) {
            (true, _, None) => Some(stack),
            (_, None, old) | (true, _, old) => old,
            // The rest of a stack stays in the hand, the old armor is stored.
            (false, Some(rest), old) => {
                if let Some(old) = old
                    && player.inventory.grant_item(old.clone()).is_err()
                {
                    self.throw(id, old);
                    return self.finish_wearing(id, place, one, slot, Some(rest), &before);
                }
                Some(rest)
            }
        };
        self.finish_wearing(id, place, one, slot, hand, &before)
    }

    fn finish_wearing(
        &mut self,
        id: ConnectionId,
        place: u8,
        worn: ItemStack,
        hand_slot: u8,
        hand: Option<ItemStack>,
        before: &[Option<ItemStack>],
    ) -> Result<(), &'static str> {
        if let Some(player) = self.players.get_mut(&id)
            && player.inventory.set_slot(place, Some(worn)).is_ok()
            && player.inventory.set_slot(hand_slot, hand).is_ok()
        {
            player.sync_changed_slots(before, &self.ids, &self.dynamic_ids);
        }
        Ok(())
    }
}

/// What one click in an open block window did: the window's slots, block
/// slots first and then the player's storage, before and after it, and the
/// stacks it threw.
pub(super) struct BlockWindowClick {
    pub before: Vec<Option<ItemStack>>,
    pub after: Vec<Option<ItemStack>>,
    pub thrown: Vec<ItemStack>,
}

impl Game {
    /// Runs one click in a chest or furnace window whose own slots hold
    /// `block_slots`, and applies its effect on the player's storage and off
    /// hand. Returns `None` when the click is refused (spectators).
    pub(super) fn click_block_window(
        &mut self,
        id: ConnectionId,
        packet: &ClickPacket,
        layout: Layout,
        mut block_slots: Vec<Option<ItemStack>>,
        reserved: &[usize],
        furnace: Option<FurnaceKind>,
    ) -> Option<BlockWindowClick> {
        let player = self.players.get_mut(&id)?;
        if player.game_mode == GameMode::Spectator {
            self.resync_open_window(id);
            return None;
        }
        let block_len = block_slots.len();
        block_slots.extend(player.read_player_storage());
        let before = block_slots;
        let before_off_hand = player.inventory.get_slot(OFF_HAND_SLOT).cloned();
        let items = &self.items;
        let recipes = self.recipes.as_ref();
        let worn = |item: &str| items.worn(item).map(|w| w.slot);
        let is_fuel = |item: &str| {
            furnace.is_some_and(|kind| recipes.is_some_and(|r| r.fuels.is_fuel(kind, item)))
        };
        let can_smelt = |item: &str| {
            furnace.is_some_and(|kind| recipes.is_some_and(|r| r.smelt(kind, item).is_some()))
        };
        let mut window = Window {
            layout,
            slots: before.clone(),
            hidden_off_hand: before_off_hand.clone(),
            cursor: player.held.cursor.take(),
            facts: Facts {
                worn: &worn,
                creative: player.game_mode == GameMode::Creative,
                reserved,
                furnace: furnace.map(|_| FurnaceFacts {
                    is_fuel: &is_fuel,
                    can_smelt: &can_smelt,
                }),
            },
            thrown: Vec::new(),
        };
        window.click(packet.click, &mut player.held.drag);
        player.held.cursor = window.cursor;
        let after = window.slots;
        for offset in 0..PLAYER_STORAGE {
            let slot = block_len + offset;
            if before[slot] != after[slot] {
                player.write_player_storage(offset, after[slot].clone());
            }
        }
        if before_off_hand != window.hidden_off_hand {
            let _ = player
                .inventory
                .set_slot(OFF_HAND_SLOT, window.hidden_off_hand.clone());
            player.send_window_slot(
                PLAYER_OFF_HAND_WINDOW_SLOT,
                window.hidden_off_hand.as_ref(),
                &self.ids,
                &self.dynamic_ids,
            );
        }
        Some(BlockWindowClick {
            before,
            after,
            thrown: window.thrown,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_wire::put_varint;

    fn hashed(slot: Option<(u32, u32, &[u32])>, body: &mut Vec<u8>) {
        let Some((item, count, components)) = slot else {
            body.push(0);
            return;
        };
        body.push(1);
        put_varint(item, body);
        put_varint(count, body);
        put_varint(components.len() as u32, body);
        for component in components {
            put_varint(*component, body);
            body.extend([1, 2, 3, 4]);
        }
        put_varint(0, body);
    }

    fn click(changed: u32) -> Vec<u8> {
        let mut body = Vec::new();
        put_varint(0, &mut body);
        put_varint(7, &mut body);
        body.extend((-999i16).to_be_bytes());
        body.push(1);
        put_varint(4, &mut body);
        put_varint(changed, &mut body);
        body
    }

    #[test]
    fn a_click_reads_its_slots_with_and_without_components() {
        let mut body = click(2);
        body.extend(36i16.to_be_bytes());
        hashed(Some((1, 64, &[])), &mut body);
        body.extend(9i16.to_be_bytes());
        hashed(None, &mut body);
        hashed(Some((5, 1, &[3, 13])), &mut body);
        let read = read_click(&body).expect("click");
        assert_eq!((read.window, read.state), (0, 7));
        let expected = Click {
            slot: -999,
            button: 1,
            mode: 4,
        };
        assert_eq!(read.click, expected);
        assert_eq!(read.changed, [(36, Some((1, 64, false))), (9, None)]);
        assert_eq!(read.cursor, Some((5, 1, true)));
        for length in 0..body.len() {
            assert!(read_click(&body[..length]).is_none(), "{length}");
        }
        body.push(0);
        assert!(read_click(&body).is_none(), "trailing byte");
    }

    #[test]
    fn a_click_cannot_list_more_slots_than_the_protocol_allows() {
        let mut body = click(MAX_CHANGED_SLOTS + 1);
        for slot in 0..=MAX_CHANGED_SLOTS {
            body.extend((slot as i16).to_be_bytes());
            hashed(None, &mut body);
        }
        hashed(None, &mut body);
        assert!(read_click(&body).is_none());
    }
}
