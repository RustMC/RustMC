//! Player inventory container and deterministic slot transactions.
//!
//! Why: items must never be lost or doubled, whatever a client clicks.
//!
//! Manages 41 slots:
//! - 9 hotbar slots (`0..=8`)
//! - 27 main inventory slots (`9..=35`)
//! - 4 armor slots, feet to head (`36..=39`), and the off hand (`40`);
//!   picked-up items never go there
//! - Active hotbar index (`0..=8`)
//! - Monotonic transaction revision counter (`revision: u64`)
//!
//! Each occupied slot holds a validated `crate::item::ItemStack` whose own
//! `max_stack()` defines its stack limit. All slot transactions guarantee strict
//! conservation of item counts. Any transaction that fails or is rejected is
//! strictly atomic and leaves the inventory unmodified.

use std::fmt;

use crate::item::{ItemStack, ItemStackError};
use crate::java_wire::read_i16_be;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::{SlotError, decode_slot};

/// Why a Set Creative Mode Slot packet was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreativeSlotError {
    /// The packet does not parse or names a window slot outside the player
    /// inventory.
    Malformed,
}

/// Number of hotbar slots (slots 0..=8).
pub const HOTBAR_SLOT_COUNT: usize = 9;

/// Number of main inventory slots (slots 9..=35).
pub const MAIN_SLOT_COUNT: usize = 27;

/// Total number of inventory slots (slots 0..=35).
pub const TOTAL_SLOT_COUNT: usize = 36;

/// Armor and off-hand slots, after the 36 that items are stored in.
pub const FEET_SLOT: u8 = 36;
pub const LEGS_SLOT: u8 = 37;
pub const CHEST_SLOT: u8 = 38;
pub const HEAD_SLOT: u8 = 39;
pub const OFF_HAND_SLOT: u8 = 40;

/// Number of armor and off-hand slots.
pub const EQUIPMENT_SLOT_COUNT: usize = 5;

/// Closed range of every slot index, armor and off hand included.
pub const ALL_SLOTS: std::ops::RangeInclusive<u8> = 0..=OFF_HAND_SLOT;

/// Closed range of valid hotbar slot indices.
pub const HOTBAR_SLOTS: std::ops::RangeInclusive<u8> = 0..=8;

/// Closed range of valid main inventory slot indices.
pub const MAIN_SLOTS: std::ops::RangeInclusive<u8> = 9..=35;

/// Closed range of all valid inventory slot indices.
pub const TOTAL_SLOTS: std::ops::RangeInclusive<u8> = 0..=35;

/// Closed range of main inventory slot indices in the Java Edition player inventory window
/// (`Java Edition protocol/Inventory`, revision 3201379, `== Player Inventory ==`: `9–35`).
pub const WINDOW_MAIN_SLOTS: std::ops::RangeInclusive<i16> = 9..=35;

/// Closed range of hotbar slot indices in the Java Edition player inventory window
/// (`Java Edition protocol/Inventory`, revision 3201379, `== Player Inventory ==`: `36–44`).
pub const WINDOW_HOTBAR_SLOTS: std::ops::RangeInclusive<i16> = 36..=44;

/// Every slot number of the Java Edition player inventory window: crafting output
/// `0`, 2×2 crafting input `1–4`, armor `5–8`, main `9–35`, hotbar `36–44`, offhand
/// `45` (`Java Edition protocol/Inventory`, revision 3201379, `== Player Inventory ==`).
pub const WINDOW_PLAYER_SLOTS: std::ops::RangeInclusive<i16> = 0..=45;
/// The 2x2 crafting grid in the same window.
pub const WINDOW_GRID: std::ops::Range<usize> = 1..5;

/// Slot number a creative client sends when it drops an item outside the window
/// (`Java Edition protocol/Packets`, revision 3868170, `Set Creative Mode Slot`:
/// "Dropping an item (by clicking outside the window) effectively sets slot -1").
pub const WINDOW_CREATIVE_DROP_SLOT: i16 = -1;

/// Errors returned by inventory transactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InventoryError {
    /// Slot index is outside the valid inventory range `0..=40`.
    InvalidSlot(u8),
    /// Slot index is outside the valid hotbar range `0..=8`.
    InvalidHotbarSlot(u8),
    /// Item count is invalid (e.g. zero or exceeding bounds).
    InvalidCount(u16),
    /// Held slot does not contain enough items to satisfy the requested consumption.
    InsufficientItems { requested: u16, available: u16 },
    /// Inventory has no available space to accept items.
    InventoryFull,
    /// Transaction revision counter reached `u64::MAX` and cannot advance.
    RevisionExhausted,
}

impl fmt::Display for InventoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSlot(slot) => {
                write!(f, "inventory slot {slot} is out of bounds (0..=40)")
            }
            Self::InvalidHotbarSlot(slot) => {
                write!(f, "hotbar slot {slot} is out of bounds (0..=8)")
            }
            Self::InvalidCount(count) => write!(f, "invalid item count {count}"),
            Self::InsufficientItems {
                requested,
                available,
            } => write!(
                f,
                "insufficient items: requested {requested}, but only {available} available"
            ),
            Self::InventoryFull => write!(f, "inventory has no available space"),
            Self::RevisionExhausted => write!(f, "inventory revision counter exhausted"),
        }
    }
}

impl std::error::Error for InventoryError {}

/// Player inventory: 36 storage slots (9 hotbar, 27 main inventory), armor, the
/// off hand and the active hotbar selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInventory {
    slots: [Option<ItemStack>; TOTAL_SLOT_COUNT],
    equipment: [Option<ItemStack>; EQUIPMENT_SLOT_COUNT],
    held_slot: u8,
    revision: u64,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self::new()
    }
}

/// What Set Creative Mode Slot asks for besides a change of the inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreativeChange {
    /// Nothing more to do.
    Done,
    /// The stack is thrown into the world.
    Thrown(ItemStack),
    /// A slot of the 2x2 grid, counted from 0, which is not part of the
    /// inventory.
    Grid(usize, Option<ItemStack>),
}

impl PlayerInventory {
    /// Creates an empty player inventory with held slot 0 and revision 0.
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; TOTAL_SLOT_COUNT],
            equipment: [const { None }; EQUIPMENT_SLOT_COUNT],
            held_slot: 0,
            revision: 0,
        }
    }

    /// Returns the currently active hotbar slot index (`0..=8`).
    pub const fn held_slot(&self) -> u8 {
        self.held_slot
    }

    /// Returns the monotonic transaction revision counter.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns a slice over all 36 inventory slots.
    pub fn slots(&self) -> &[Option<ItemStack>] {
        &self.slots
    }

    /// Returns a reference to the item stack in the currently active held hotbar slot, if any.
    pub fn held_item(&self) -> Option<&ItemStack> {
        self.get_slot(self.held_slot)
    }

    /// Computes the next revision without mutating state so failed checks remain atomic.
    const fn next_revision(&self) -> Result<u64, InventoryError> {
        match self.revision.checked_add(1) {
            Some(next) => Ok(next),
            None => Err(InventoryError::RevisionExhausted),
        }
    }

    /// Returns the total count of all items across all 36 inventory slots.
    pub fn total_item_count(&self) -> u64 {
        self.all_slots()
            .flatten()
            .map(|s| u64::from(s.count()))
            .sum()
    }

    /// Sets the active hotbar slot.
    ///
    /// The slot index must be within the hotbar range `0..=8`.
    /// On success, the monotonic revision counter is incremented.
    /// On rejection, the held slot and revision are unchanged.
    pub fn set_held_slot(&mut self, slot: u8) -> Result<(), InventoryError> {
        if !HOTBAR_SLOTS.contains(&slot) {
            return Err(InventoryError::InvalidHotbarSlot(slot));
        }
        let next_revision = self.next_revision()?;
        self.held_slot = slot;
        self.revision = next_revision;
        Ok(())
    }

    /// Gets a reference to the item stack in the given slot, or `None` if empty
    /// or if `slot` is out of bounds (`slot >= 36`).
    pub fn get_slot(&self, slot: u8) -> Option<&ItemStack> {
        self.all_slots().nth(usize::from(slot))?.as_ref()
    }

    /// Maps a protocol player inventory window slot (`9..=35` main inventory,
    /// `36..=44` hotbar; `Java Edition protocol/Inventory`, revision 3201379,
    /// `== Player Inventory ==`) to its [`PlayerInventory`] slot index
    /// (`9..=35` main inventory, `0..=8` hotbar).
    #[must_use]
    pub const fn window_slot_to_index(window_slot: i16) -> Option<u8> {
        match window_slot {
            5 => Some(HEAD_SLOT),
            6 => Some(CHEST_SLOT),
            7 => Some(LEGS_SLOT),
            8 => Some(FEET_SLOT),
            9..=35 => Some(window_slot as u8),
            36..=44 => Some((window_slot - 36) as u8),
            45 => Some(OFF_HAND_SLOT),
            _ => None,
        }
    }

    /// The player inventory window slot that shows slot `index`.
    #[must_use]
    pub const fn index_to_window_slot(index: u8) -> Option<i16> {
        match index {
            0..=8 => Some(index as i16 + 36),
            9..=35 => Some(index as i16),
            FEET_SLOT..=HEAD_SLOT => Some(8 - (index - FEET_SLOT) as i16),
            OFF_HAND_SLOT => Some(45),
            _ => None,
        }
    }

    /// Every slot in index order, armor and off hand last.
    pub fn all_slots(&self) -> impl Iterator<Item = &Option<ItemStack>> {
        self.slots.iter().chain(&self.equipment)
    }

    fn slot_mut(&mut self, index: u8) -> Option<&mut Option<ItemStack>> {
        self.slots
            .iter_mut()
            .chain(&mut self.equipment)
            .nth(usize::from(index))
    }

    /// Applies Set Creative Mode Slot: `Slot` (Short) then `Clicked Item`
    /// (Slot). Armor (`5..=8`), main inventory (`9..=35`), hotbar (`36..=44`) and
    /// off-hand (`45`) window slots are stored; crafting slots are accepted and
    /// not stored; a drop (`-1`) returns the decoded stack so the caller can
    /// throw it. An item carrying a component RustMC does not model yet is
    /// valid creative input: the slot is cleared rather than the player kicked.
    ///
    /// Sources: minecraft.wiki `Java Edition protocol/Packets` (Set Creative
    /// Mode Slot), `Java Edition protocol/Slot data`, `Java Edition
    /// protocol/Inventory` (Player Inventory).
    pub fn apply_creative_slot(
        &mut self,
        body: &[u8],
        ids: &ProtocolIds,
        dynamic: &DynamicRegistryIds,
        max_stack: impl Fn(&str) -> Option<u16>,
    ) -> Result<CreativeChange, CreativeSlotError> {
        let (window_slot, rest) = read_i16_be(body).map_err(|_| CreativeSlotError::Malformed)?;
        if window_slot != WINDOW_CREATIVE_DROP_SLOT && !WINDOW_PLAYER_SLOTS.contains(&window_slot) {
            return Err(CreativeSlotError::Malformed);
        }
        let decoded = match decode_slot(rest, ids, dynamic) {
            Ok((stack, consumed)) if consumed == rest.len() => stack,
            Err(SlotError::UnsupportedComponent(_)) => None,
            Err(SlotError::InvalidStack(ItemStackError::InvalidCount(_))) => {
                return Ok(CreativeChange::Done);
            }
            _ => return Err(CreativeSlotError::Malformed),
        };
        // The packet does not say how many fit in a stack; more than that is
        // not stored, as on the official server.
        let stack = match decoded {
            Some(stack) => {
                let Some(max_stack) = max_stack(stack.item()) else {
                    return Ok(CreativeChange::Done);
                };
                match stack.with_max_stack(max_stack) {
                    Ok(stack) => Some(stack),
                    Err(_) => return Ok(CreativeChange::Done),
                }
            }
            None => None,
        };
        if window_slot == WINDOW_CREATIVE_DROP_SLOT {
            return Ok(stack.map_or(CreativeChange::Done, CreativeChange::Thrown));
        }
        if let Ok(slot) = usize::try_from(window_slot)
            && WINDOW_GRID.contains(&slot)
        {
            return Ok(CreativeChange::Grid(slot - WINDOW_GRID.start, stack));
        }
        if let Some(index) = Self::window_slot_to_index(window_slot) {
            self.set_slot(index, stack)
                .map_err(|_| CreativeSlotError::Malformed)?;
        }
        Ok(CreativeChange::Done)
    }

    /// Gets a reference to the item stack at a protocol player inventory window
    /// slot (`9..=35` main inventory, `36..=44` hotbar), or `None` if empty or
    /// outside `9..=44`.
    #[must_use]
    pub fn get_window_slot(&self, window_slot: i16) -> Option<&ItemStack> {
        Self::window_slot_to_index(window_slot).and_then(|slot| self.get_slot(slot))
    }

    /// Sets the item stack in a specific slot (`0..=40`).
    ///
    /// On success, the revision counter increments.
    /// On rejection (slot out of bounds or revision exhausted), state and revision are untouched.
    pub fn set_slot(&mut self, slot: u8, stack: Option<ItemStack>) -> Result<(), InventoryError> {
        let next_revision = self.next_revision();
        let target = self
            .slot_mut(slot)
            .ok_or(InventoryError::InvalidSlot(slot))?;
        let next_revision = next_revision?;
        *target = stack;
        self.revision = next_revision;
        Ok(())
    }

    /// Deterministically swaps the contents of two slots (`0..=40`).
    ///
    /// Strictly atomic: if either slot index is out of bounds or revision is exhausted,
    /// no modification is performed, no items are lost or duplicated, and an error is returned.
    /// On success, revision is incremented.
    pub fn swap_slots(&mut self, slot_a: u8, slot_b: u8) -> Result<(), InventoryError> {
        for slot in [slot_a, slot_b] {
            if !ALL_SLOTS.contains(&slot) {
                return Err(InventoryError::InvalidSlot(slot));
            }
        }
        let next_revision = self.next_revision()?;
        let first = self.slot_mut(slot_a).and_then(Option::take);
        let second = self
            .slot_mut(slot_b)
            .and_then(|slot| std::mem::replace(slot, first.clone()));
        if let Some(slot) = self.slot_mut(slot_a) {
            *slot = if slot_a == slot_b { first } else { second };
        }
        self.revision = next_revision;
        Ok(())
    }

    /// Grants `stack` to the inventory, stacking with existing compatible stacks
    /// first, then filling empty slots in slot order (`0..=35`).
    ///
    /// Returns `Ok(remaining)` where `remaining` is the count of items that could
    /// not fit into the inventory (`0` if all items were granted).
    ///
    /// Conservation of item counts: any placed items are accounted for, and any
    /// items that cannot fit are returned in `remaining`. If no items can fit because
    /// the inventory has no capacity, `Err(InventoryError::InventoryFull)` is returned
    /// and the inventory is completely unmodified.
    ///
    /// If rejected (inventory full or revision exhausted), the operation is
    /// strictly atomic: no state is modified and revision is not incremented.
    pub fn grant_item(&mut self, stack: ItemStack) -> Result<u16, InventoryError> {
        // Calculate available capacity for this stack across all slots.
        let mut available_capacity: usize = 0;
        for slot in &self.slots {
            match slot {
                Some(existing) if existing.can_stack_with(&stack) => {
                    available_capacity +=
                        usize::from(existing.max_stack().saturating_sub(existing.count()));
                }
                None => {
                    available_capacity += usize::from(stack.max_stack());
                }
                _ => {}
            }
        }

        if available_capacity == 0 {
            return Err(InventoryError::InventoryFull);
        }

        let next_revision = self.next_revision()?;
        let mut pending = Some(stack);

        // Pass 1: Top up existing compatible stacks in deterministic slot order (0..=35).
        for slot in &mut self.slots {
            let Some(incoming) = pending.take() else {
                break;
            };
            if let Some(existing) = slot
                && existing.can_stack_with(&incoming)
            {
                let space = existing.max_stack().saturating_sub(existing.count());
                if space > 0 {
                    match incoming.split(space) {
                        Ok((taken, rest)) => {
                            let overflow = existing.add(taken.count());
                            debug_assert_eq!(overflow, 0);
                            pending = rest;
                        }
                        Err(returned) => {
                            pending = Some(returned);
                        }
                    }
                    continue;
                }
            }
            pending = Some(incoming);
        }

        // Pass 2: Place remainder into empty slots in deterministic slot order (0..=35).
        for slot in &mut self.slots {
            let Some(incoming) = pending.take() else {
                break;
            };
            if slot.is_none() {
                let limit = incoming.max_stack();
                match incoming.split(limit) {
                    Ok((placed, rest)) => {
                        *slot = Some(placed);
                        pending = rest;
                    }
                    Err(returned) => {
                        pending = Some(returned);
                    }
                }
            } else {
                pending = Some(incoming);
            }
        }

        let remainder = pending.map_or(0, |rem| rem.count());
        self.revision = next_revision;
        Ok(remainder)
    }

    /// Returns `stack` to the player's inventory in the order measured on
    /// official 26.3 when closing a window: top up the selected hotbar slot
    /// first, then the off-hand slot, then matching stacks in `0..36` (hotbar
    /// then main), then empty slots in `0..36`. Never places into an empty
    /// off-hand slot.
    pub fn return_item(&mut self, stack: ItemStack) -> Result<u16, InventoryError> {
        let mut available_capacity: usize = 0;
        if let Some(existing) = self.get_slot(OFF_HAND_SLOT)
            && existing.can_stack_with(&stack)
        {
            available_capacity +=
                usize::from(existing.max_stack().saturating_sub(existing.count()));
        }
        for slot in &self.slots {
            match slot {
                Some(existing) if existing.can_stack_with(&stack) => {
                    available_capacity +=
                        usize::from(existing.max_stack().saturating_sub(existing.count()));
                }
                None => {
                    available_capacity += usize::from(stack.max_stack());
                }
                _ => {}
            }
        }
        if available_capacity == 0 {
            return Err(InventoryError::InventoryFull);
        }

        let next_revision = self.next_revision()?;
        let mut pending = Some(stack);
        let held = self.held_slot;

        // Pass 1: Top up existing compatible stacks: held slot, off-hand, then 0..36.
        let top_up_order = [held, OFF_HAND_SLOT]
            .into_iter()
            .chain((0..36u8).filter(|&i| i != held));
        for idx in top_up_order {
            let Some(incoming) = pending.take() else {
                break;
            };
            if let Some(Some(existing)) = self.slot_mut(idx)
                && existing.can_stack_with(&incoming)
            {
                let space = existing.max_stack().saturating_sub(existing.count());
                if space > 0 {
                    match incoming.split(space) {
                        Ok((taken, rest)) => {
                            let overflow = existing.add(taken.count());
                            debug_assert_eq!(overflow, 0);
                            pending = rest;
                        }
                        Err(returned) => {
                            pending = Some(returned);
                        }
                    }
                    continue;
                }
            }
            pending = Some(incoming);
        }

        // Pass 2: Place remainder into empty slots in 0..36.
        for slot in &mut self.slots {
            let Some(incoming) = pending.take() else {
                break;
            };
            if slot.is_none() {
                let limit = incoming.max_stack();
                match incoming.split(limit) {
                    Ok((placed, rest)) => {
                        *slot = Some(placed);
                        pending = rest;
                    }
                    Err(returned) => {
                        pending = Some(returned);
                    }
                }
            } else {
                pending = Some(incoming);
            }
        }

        let remainder = pending.map_or(0, |rem| rem.count());
        self.revision = next_revision;
        Ok(remainder)
    }

    /// Takes `count` items from the active hotbar slot; see [`Self::consume`].
    pub fn consume_held(&mut self, count: u16) -> Result<ItemStack, InventoryError> {
        self.consume(self.held_slot, count)
    }

    /// Takes `count` items from a slot and returns them, leaving the rest.
    ///
    /// Strictly atomic: when the slot holds fewer items, `count` is 0 or the
    /// revision is exhausted, nothing changes.
    pub fn consume(&mut self, slot: u8, count: u16) -> Result<ItemStack, InventoryError> {
        if count == 0 {
            return Err(InventoryError::InvalidCount(0));
        }
        let next_revision = self.next_revision();
        let target = self
            .slot_mut(slot)
            .ok_or(InventoryError::InvalidSlot(slot))?;
        let available = target.as_ref().map_or(0, ItemStack::count);
        let insufficient = InventoryError::InsufficientItems {
            requested: count,
            available,
        };
        if available < count {
            return Err(insufficient);
        }
        let next_revision = next_revision?;
        let stack = target.take().ok_or(insufficient)?;
        match stack.split(count) {
            Ok((taken, rest)) => {
                *target = rest;
                self.revision = next_revision;
                Ok(taken)
            }
            Err(stack) => {
                *target = Some(stack);
                Err(InventoryError::InvalidCount(count))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::DEFAULT_MAX_STACK;

    #[test]
    fn error_display_coverage() {
        let errs = [
            InventoryError::InvalidSlot(40),
            InventoryError::InvalidHotbarSlot(12),
            InventoryError::InvalidCount(0),
            InventoryError::InsufficientItems {
                requested: 10,
                available: 2,
            },
            InventoryError::InventoryFull,
            InventoryError::RevisionExhausted,
        ];
        for err in &errs {
            let msg = err.to_string();
            assert!(!msg.is_empty());
        }
    }

    #[test]
    fn inventory_transactional_invariants_cannot_be_bypassed() {
        let mut inv = PlayerInventory::default();
        assert_eq!(inv, PlayerInventory::new());
        let initial_rev = inv.revision();

        // 1. Invalid slot rejected without modifying revision
        assert_eq!(
            inv.set_slot(
                41,
                Some(ItemStack::try_new("minecraft:apple", 2, DEFAULT_MAX_STACK).unwrap())
            ),
            Err(InventoryError::InvalidSlot(41))
        );
        assert_eq!(inv.revision(), initial_rev);

        // 2. Valid set_slot increments revision
        inv.set_slot(
            5,
            Some(ItemStack::try_new("minecraft:apple", 2, DEFAULT_MAX_STACK).unwrap()),
        )
        .unwrap();
        assert_eq!(inv.revision(), initial_rev + 1);
        assert_eq!(inv.get_slot(5).unwrap().count(), 2);
        assert_eq!(inv.get_slot(5).unwrap().item(), "minecraft:apple");

        // 3. Transactions are strictly checked; no direct mutable slot reference
        assert!(inv.get_slot(36).is_none());
    }

    #[test]
    fn revision_exhaustion_is_atomic_for_all_transactions() {
        let mut inv = PlayerInventory::new();
        let apples = ItemStack::try_new("minecraft:apple", 5, DEFAULT_MAX_STACK).unwrap();
        let sword = ItemStack::try_new("minecraft:diamond_sword", 1, 1).unwrap();
        inv.set_slot(0, Some(apples.clone())).unwrap();
        inv.set_slot(1, Some(sword)).unwrap();
        inv.revision = u64::MAX;

        let snapshot_slots = inv.slots().to_vec();
        let snapshot_held = inv.held_slot();

        let assert_unchanged = |inv: &PlayerInventory| {
            assert_eq!(inv.slots(), snapshot_slots.as_slice());
            assert_eq!(inv.held_slot(), snapshot_held);
            assert_eq!(inv.revision(), u64::MAX);
        };

        assert_eq!(
            inv.set_slot(2, Some(apples.clone())),
            Err(InventoryError::RevisionExhausted)
        );
        assert_unchanged(&inv);

        assert_eq!(inv.swap_slots(0, 1), Err(InventoryError::RevisionExhausted));
        assert_unchanged(&inv);

        assert_eq!(inv.set_held_slot(1), Err(InventoryError::RevisionExhausted));
        assert_unchanged(&inv);

        assert_eq!(
            inv.grant_item(apples),
            Err(InventoryError::RevisionExhausted)
        );
        assert_unchanged(&inv);

        assert_eq!(inv.consume_held(1), Err(InventoryError::RevisionExhausted));
        assert_unchanged(&inv);
    }
}
