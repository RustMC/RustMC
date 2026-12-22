//! The shared world of the playable server: columns of block-state ids and
//! chunk streaming.
//!
//! Why: every player reads and changes the same blocks.
//! Done: see submodules. Terrain comes from `crate::worldgen`.

pub mod column;
/// Flat ground for tests; never in the server binary.
#[cfg(test)]
pub mod flat;
pub mod store;
pub mod view;
pub mod workers;
