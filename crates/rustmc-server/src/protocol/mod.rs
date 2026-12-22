//! Protocol decoders, encoders, and state tracking for Java Edition.
//!
//! Why: what bytes mean is kept apart from what the game does with them, so
//! each can be tested alone.
//!
//! Submodules are reached by path (`protocol::movement::...`); they are not
//! glob re-exported because several define helpers with the same names.

// Tests read these packets as a client would.
#[cfg_attr(not(test), allow(dead_code))]
pub mod chat;
pub mod entity_spawn;
pub mod ids;
pub mod movement;
// Tests read these packets as a client would.
#[cfg_attr(not(test), allow(dead_code))]
pub mod player_info;
pub mod slot;
