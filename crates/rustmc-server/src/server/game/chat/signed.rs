//! Signed chat in the game: taking a player's key, checking what they write
//! with it, and telling them why something was refused.
//!
//! Why: with it, a message cannot be made up or changed by anybody but the
//! account it names, and the server says so before others see it.
//! Done: keys, chat, the arguments of commands, seen messages, and the setting
//! `enforce-secure-profile`.
//! TODO: signatures of messages that were sent long before they arrive.
//!
//! Sources: every rule tried on the official 26.3 server,
//! `docs/provenance/chat.md`.

use super::commands;
use super::session::{ChatSession, Refused, Written};
use super::{Game, MALFORMED_CHAT};
use crate::java_packets::play::clientbound;
use crate::java_wire::read_varint;
use crate::net::chat_keys::PlayerKey;
use crate::net::framing::Packet;
use crate::protocol::chat::{
    LastSeenUpdate, SessionUpdate, Signature, Signed, SignedChatCommandPacket, chat_refused,
};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::log;

/// Why a key or a claim ends a connection, as keys the client translates.
const FORGED_KEY: &str = "multiplayer.disconnect.invalid_public_key_signature";
const OLDER_KEY: &str = "multiplayer.disconnect.expired_public_key";
const FALSE_CLAIM: &str = "multiplayer.disconnect.chat_validation_failed";

impl Game {
    /// Whether nobody can chat without a key. Only where accounts are checked,
    /// and only while the server can check keys.
    pub(in crate::server::game) fn needs_chat_key(&self) -> bool {
        self.config.online_mode && self.config.enforce_secure_profile && self.chat_keys.is_some()
    }

    /// Player Session: the key a player signs with from now on.
    pub(in crate::server::game) fn chat_session(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let update = SessionUpdate::decode_payload(body).map_err(|_| MALFORMED_CHAT)?;
        let key = PlayerKey::from_der(&update.public_key).ok_or(MALFORMED_CHAT)?;
        let (Some(keys), Some(player)) = (&self.chat_keys, self.players.get_mut(&id)) else {
            return Ok(());
        };
        if let Some(current) = &player.chat_session {
            if current.sent.public_key == update.public_key {
                return Ok(());
            }
            if update.expires_at < current.sent.expires_at {
                self.remove_player_translated(id, OLDER_KEY);
                return Ok(());
            }
        }
        if !keys.vouch_for(
            &player.profile.uuid,
            update.expires_at,
            &update.public_key,
            &update.key_signature,
        ) {
            self.remove_player_translated(id, FORGED_KEY);
            return Ok(());
        }
        player.chat_session = Some(ChatSession::new(update, key));
        self.announce_chat_key(id);
        // Checking a key takes time, so nobody may send one after the other.
        let limit = self.config.command_spam_threshold_seconds;
        self.stop_spam(id, limit, |player| &mut player.command_spam);
        Ok(())
    }

    /// Acknowledge Message: how many more messages a player got.
    pub(in crate::server::game) fn chat_seen(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let count = match read_varint(body) {
            Ok(Some((count, used))) if used == body.len() => count,
            _ => return Err(MALFORMED_CHAT),
        };
        if let Some(player) = self.players.get_mut(&id)
            && player.seen_messages.move_on(count).is_err()
        {
            self.remove_player_translated(id, FALSE_CLAIM);
        }
        Ok(())
    }

    /// The messages a player says to have seen. `None`: the claim was false,
    /// and they are gone.
    pub(super) fn seen_by(
        &mut self,
        id: ConnectionId,
        update: &LastSeenUpdate,
    ) -> Option<Vec<Signature>> {
        let claim = self.players.get_mut(&id)?.seen_messages.claim(update);
        if claim.is_err() {
            self.remove_player_translated(id, FALSE_CLAIM);
        }
        claim.ok()
    }

    /// Checks what a player wrote. `None` is a message without a signature,
    /// from somebody who needs none.
    pub(super) fn check_written(
        &mut self,
        id: ConnectionId,
        written: &Written,
    ) -> Result<Option<Signed>, Refused> {
        let needs_key = self.needs_chat_key();
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(None);
        };
        match &mut player.chat_session {
            Some(session) => session.check(&player.profile.uuid, written).map(Some),
            None if needs_key => Err(Refused::NoKey),
            None => Ok(None),
        }
    }

    /// Checks the signed argument of a command, if it has one.
    pub(super) fn check_command(
        &mut self,
        id: ConnectionId,
        packet: &SignedChatCommandPacket,
        seen: &[Signature],
    ) -> Result<Option<Signed>, Refused> {
        let argument = commands::message_argument(&packet.command);
        let signature = match (argument, packet.argument_signatures.as_slice()) {
            (None, []) => return Ok(None),
            (Some(_), []) => None,
            (Some((name, _)), [only]) if only.name == name => Some(&only.signature),
            _ => {
                if let Some(player) = self.players.get_mut(&id)
                    && let Some(session) = &mut player.chat_session
                {
                    session.break_off();
                }
                return Err(Refused::Command);
            }
        };
        self.check_written(
            id,
            &Written {
                text: argument.map_or("", |(_, text)| text),
                timestamp: packet.timestamp,
                salt: packet.salt,
                signature,
                seen,
            },
        )
    }

    /// Logs that a message did not fit and tells its writer. Such messages
    /// count for the limits, so nobody can fill the log with them.
    pub(super) fn refuse_written(&self, id: ConnectionId, refused: Refused) {
        if let Some(player) = self.players.get(&id) {
            log::event(
                "chat_refused",
                &[("name", &player.profile.name), ("reason", &refused.text())],
            );
            self.explain_refusal(id, refused.text());
        }
    }

    /// Tells a player why nobody got what they wrote.
    pub(super) fn explain_refusal(&self, id: ConnectionId, reason: &str) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        if let Ok(body) = chat_refused(reason) {
            // Shown even with chat turned off: it is why.
            player.handle.send(Outgoing::Packet(Packet {
                id: clientbound::SYSTEM_CHAT,
                body,
            }));
        }
    }
}
