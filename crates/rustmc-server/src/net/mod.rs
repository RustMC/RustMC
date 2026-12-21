//! Network layer of the playable server: connection framing, encryption,
//! player identity and the login sequence.
//!
//! Why: players share one world, so connections need shared, authenticated
//! sessions.
//! Done: see each submodule. Not done: proxy protocols, transfer packets.

pub mod configuration;
pub mod crypto;
pub mod framing;
pub mod identity;
pub mod login;
pub mod session_server;
