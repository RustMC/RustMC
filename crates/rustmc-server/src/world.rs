//! Containers, inventories and other world rules.
//!
//! Why: these rules work on plain data, without packets or sockets.

pub mod block_entity;
pub mod container;
pub mod direction;
pub mod enchantment;
pub mod inventory;

#[cfg(test)]
mod tests_container;
#[cfg(test)]
mod tests_inventory;

pub use block_entity::*;
pub use direction::Direction;
pub use inventory::{
    HOTBAR_SLOT_COUNT, HOTBAR_SLOTS, InventoryError, MAIN_SLOT_COUNT, MAIN_SLOTS, PlayerInventory,
    TOTAL_SLOT_COUNT, TOTAL_SLOTS, WINDOW_HOTBAR_SLOTS, WINDOW_MAIN_SLOTS,
};
