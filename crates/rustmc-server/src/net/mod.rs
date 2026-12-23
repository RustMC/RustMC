//! Network layer of the playable server: connection framing, encryption,
//! player identity and the login sequence.
//!
//! Why: players share one world, so connections need shared, authenticated
//! sessions.
//! Done: see each submodule.
//! TODO: proxy protocols, transfer packets.

pub mod chat_keys;
pub mod configuration;
pub mod crypto;
pub mod framing;
pub mod identity;
pub mod login;
pub mod session_server;
