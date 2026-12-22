//! The key a player signs chat with, and the check of what they sign.
//!
//! Why: each message is tied to the one before it, so that none can be taken
//! out, put in or moved. After one that does not fit, nothing later can be
//! trusted either, until the client starts over with a new key.
//! Done: the order, the time, the end of the key and the signature.
//!
//! Sources: every rule tried on the official 26.3 server,
//! `docs/provenance/chat.md`.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::net::chat_keys::PlayerKey;
use crate::protocol::chat::{SessionUpdate, Signature, Signed, SignedBody};

/// Why a message is not passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not signed, although the player has a key or needs one.
    NoKey,
    KeyEnded,
    /// Something before it did not fit.
    Broken,
    OutOfOrder,
    Invalid,
    /// The signatures do not belong to the arguments of the command.
    Command,
}

impl Refused {
    /// The key of the text the client shows.
    pub fn text(self) -> &'static str {
        match self {
            Self::NoKey => "chat.disabled.missingProfileKey",
            Self::KeyEnded => "chat.disabled.expiredProfileKey",
            Self::Broken => "chat.disabled.chain_broken",
            Self::OutOfOrder => "chat.disabled.out_of_order_chat",
            Self::Invalid => "chat.disabled.invalid_signature",
            Self::Command => "chat.disabled.invalid_command_signature",
        }
    }
}

/// What a player wrote, before it is checked.
#[derive(Debug, Clone, Copy)]
pub struct Written<'a> {
    pub text: &'a str,
    pub timestamp: i64,
    pub salt: i64,
    pub signature: Option<&'a Signature>,
    /// The messages they had seen.
    pub seen: &'a [Signature],
}

/// A player's key and their messages so far.
#[derive(Debug, Clone)]
pub struct ChatSession {
    /// As the client sent it; other clients get the same.
    pub sent: SessionUpdate,
    key: PlayerKey,
    next_index: i32,
    last_timestamp: i64,
    broken: bool,
}

impl ChatSession {
    pub fn new(sent: SessionUpdate, key: PlayerKey) -> Self {
        Self {
            sent,
            key,
            next_index: 0,
            last_timestamp: i64::MIN,
            broken: false,
        }
    }

    pub fn has_ended(&self) -> bool {
        self.sent.expires_at <= millis_now()
    }

    /// Nothing signed with this key is accepted any more.
    pub fn break_off(&mut self) {
        self.broken = true;
    }

    /// Checks the next message of the player `sender`.
    pub fn check(&mut self, sender: &[u8; 16], written: &Written) -> Result<Signed, Refused> {
        let signature = written.signature.ok_or(Refused::NoKey)?;
        if self.has_ended() {
            return Err(Refused::KeyEnded);
        }
        if self.broken {
            return Err(Refused::Broken);
        }
        // Until everything fits, this message ends the chain.
        self.broken = true;
        if written.timestamp < self.last_timestamp {
            return Err(Refused::OutOfOrder);
        }
        let index = self.next_index;
        let body = SignedBody {
            sender,
            session_id: &self.sent.session_id,
            index,
            salt: written.salt,
            timestamp: written.timestamp,
            text: written.text,
            seen: written.seen,
        };
        if !self.key.signed(&body.bytes(), signature) {
            return Err(Refused::Invalid);
        }
        self.broken = false;
        self.next_index = index.wrapping_add(1);
        self.last_timestamp = written.timestamp;
        Ok(Signed {
            signature: Signature::clone(signature),
            index,
            seen: written.seen.to_vec(),
        })
    }
}

fn millis_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

#[cfg(test)]
mod tests;
