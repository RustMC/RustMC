//! Containers, inventories and other world rules.
//!
//! Why: these rules work on plain data, without packets or sockets.

pub mod container;
pub mod direction;
// Waits for the enchanting table and the anvil.
#[allow(dead_code)]
pub mod enchantment;
pub mod inventory;

#[cfg(test)]
mod tests_container;
#[cfg(test)]
mod tests_inventory;

pub use direction::Direction;
