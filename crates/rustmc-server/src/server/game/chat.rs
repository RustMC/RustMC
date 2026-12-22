//! Chat and the command entry points: player chat relayed to everyone,
//! commands from players and the console, and the system messages they send.
//!
//! Why: chat and commands are how players talk to each other and to the
//! server; both pass through the game loop so they see one consistent world.
//! Done: chat relayed as messages of the player, with their signature, and
//! `/say` in its own chat type;
//! what each player wants to see; chat with illegal characters or too much of it
//! kicks;
//! commands from Chat Command and Signed Chat Command; console lines run at
//! the highest permission level; replies to the sender (or the console log);
//! each command logged.
//! TODO: `/me`, `/msg` and `/teammsg`; the other message arguments show no
//! signature to others, since only `/say` sends its text on.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Chat Message,
//! Chat Command, Signed Chat Command, System Chat Message, Entity Event),
//! `Chat` (the "Illegal characters in chat" kick for `§` and control
//! characters), `Entity statuses` (24 to 28 set a player's permission level 0
//! to 4).

mod seen;
mod session;
mod signed;
mod spam;

use std::sync::Arc;

use super::command_run::UNKNOWN_PLAYER;
use super::commands::{self, Command, required_level};
use super::{Game, Player};
use crate::java_packets::play::{clientbound, serverbound};
use crate::java_wire::read_varint;
use crate::net::framing::Packet;
use crate::net::identity::GameProfile;
use crate::protocol::chat::{
    ChatCommandPacket, ChatComponent, ChatName, ChatPacket, PlayerChat, Signature, Signed,
    SignedChatCommandPacket, SystemChatMessagePacket, disguised_chat,
};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::log;
use crate::server::ops::MAX_LEVEL;
use crate::server::profiles::{Answer, Request};

use session::{Refused, Written};

pub use seen::SeenMessages;
pub use session::ChatSession;
pub use spam::SpamCount;

/// Why chat ends a connection, as a key the client translates.
const ILLEGAL_CHAT: &str = "multiplayer.disconnect.illegal_characters";
/// Why too much chat or too many commands end a connection.
const SPAM: &str = "disconnect.spam";
/// Why a player who confirms no messages is disconnected.
const TOO_MANY_WAITING: &str = "multiplayer.disconnect.too_many_pending_chats";
/// What a player is told who writes with their own chat turned off.
const CHAT_IS_OFF: &str = "chat.disabled.options";
/// Why a malformed chat packet ends a connection.
pub const MALFORMED_CHAT: &str = "Invalid packet";
/// Entity status that sets a player's permission level 0; levels 1 to 4
/// follow it.
pub const OP_LEVEL_STATUS_BASE: u8 = 24;
/// Chat types: what a player types, and `/say`.
const CHAT: &str = "minecraft:chat";
const SAY: &str = "minecraft:say_command";
/// The name `say` and logs use for the console.
pub const CONSOLE_NAME: &str = "Server";

/// Who ran a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    Console,
    Player(ConnectionId),
}

/// A System Chat Message body for plain `text`.
pub fn system_message(text: &str) -> Option<Packet> {
    packet_of(&SystemChatMessagePacket::chat_text(text).ok()?)
}

/// A System Chat Message body for styled text.
pub fn system_component(content: ChatComponent) -> Option<Packet> {
    packet_of(&SystemChatMessagePacket::chat(content).ok()?)
}

fn packet_of(message: &SystemChatMessagePacket) -> Option<Packet> {
    let encoded = message.encode_packet();
    let (_, id_len) = read_varint(&encoded).ok()??;
    Some(Packet {
        id: clientbound::SYSTEM_CHAT,
        body: encoded[id_len..].to_vec(),
    })
}

/// Whether vanilla would refuse this chat text: the section sign and
/// control characters.
fn is_illegal(text: &str) -> bool {
    text.chars().any(|c| c == '§' || c < ' ' || c == '\u{7f}')
}

fn no_permission(name: &str) -> String {
    format!("You do not have permission to use /{name}")
}

impl Player {
    /// Shows a System Chat Message, unless they turned all chat off.
    pub(super) fn tell(&self, message: Packet) {
        if self.chat_mode.shows_system() {
            self.handle.send(Outgoing::Packet(message));
        }
    }
}

impl Game {
    /// Chat Message: relayed to every player.
    pub(super) fn chat(&mut self, id: ConnectionId, body: &[u8]) -> Result<(), &'static str> {
        let message = ChatPacket::decode_payload(body).map_err(|_| MALFORMED_CHAT)?;
        if is_illegal(&message.message) {
            self.remove_player_translated(id, ILLEGAL_CHAT);
            return Ok(());
        }
        let Some(player) = self.players.get(&id) else {
            return Ok(());
        };
        let (profile, hidden) = (player.profile.clone(), !player.chat_mode.shows_system());
        let Some(seen) = self.seen_by(id, &message.last_seen) else {
            return Ok(());
        };
        if hidden {
            self.explain_refusal(id, CHAT_IS_OFF);
            return Ok(());
        }
        let written = Written {
            text: &message.message,
            timestamp: message.timestamp,
            salt: message.salt,
            signature: message.signature.as_ref(),
            seen: &seen,
        };
        match self.check_written(id, &written) {
            Ok(signed) => self.send_written(&profile, CHAT, &written, signed.as_ref()),
            Err(refused) => self.refuse_written(id, refused),
        }
        let limit = self.config.chat_spam_threshold_seconds;
        self.stop_spam(id, limit, |player| &mut player.chat_spam);
        Ok(())
    }

    /// Sends what a player wrote to everyone who wants to see it, in the chat
    /// type `kind`.
    fn send_written(
        &mut self,
        from: &GameProfile,
        kind: &str,
        written: &Written,
        signed: Option<&Signed>,
    ) {
        log::event(
            "chat",
            &[
                ("name", &from.name),
                ("signed", &signed.is_some()),
                ("message", &written.text),
            ],
        );
        let Some(kind) = self.dynamic_ids.chat_type_id(kind) else {
            return;
        };
        let chat = PlayerChat {
            name: &from.name,
            uuid: &from.uuid,
            text: written.text,
            timestamp: written.timestamp,
            salt: written.salt,
            kind,
            signed,
        };
        let mut never_answer = Vec::new();
        for (id, player) in &mut self.players {
            if !player.chat_mode.shows_players() {
                continue;
            }
            let Ok(body) = chat.body(player.chat_index, &player.signature_memory) else {
                continue;
            };
            player.chat_index = player.chat_index.wrapping_add(1);
            player.handle.send(Outgoing::Packet(Packet {
                id: clientbound::PLAYER_CHAT,
                body,
            }));
            if let Some(signed) = signed {
                player
                    .signature_memory
                    .remember(&signed.seen, &signed.signature);
                if !player
                    .seen_messages
                    .sent(Signature::clone(&signed.signature))
                {
                    never_answer.push(*id);
                }
            }
        }
        for id in never_answer {
            self.remove_player_translated(id, TOO_MANY_WAITING);
        }
    }

    /// Counts a message or command just handled and disconnects its player if
    /// that was too much. Operators may write as much as they like.
    fn stop_spam(
        &mut self,
        id: ConnectionId,
        limit: i32,
        count: impl Fn(&mut Player) -> &mut SpamCount,
    ) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if !count(player).allows(limit) && self.level_of(Sender::Player(id)) == 0 {
            self.remove_player_translated(id, SPAM);
        }
    }

    /// `/say`: `text` to everyone, from the sender.
    pub(super) fn say(&self, sender: Sender, text: &str) {
        let Some(kind) = self.dynamic_ids.chat_type_id(SAY) else {
            return;
        };
        let from = match sender {
            Sender::Console => ChatName::Plain(CONSOLE_NAME),
            Sender::Player(id) => match self.players.get(&id) {
                Some(player) => ChatName::Player {
                    name: &player.profile.name,
                    uuid: &player.profile.uuid,
                },
                None => return,
            },
        };
        if let Ok(body) = disguised_chat(text, kind, from) {
            let packet = Packet {
                id: clientbound::DISGUISED_CHAT,
                body,
            };
            self.broadcast_to(packet, |player| player.chat_mode.shows_players());
        }
    }

    /// Chat Command and Signed Chat Command.
    pub(super) fn chat_command(
        &mut self,
        id: ConnectionId,
        packet_id: u32,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let sender = Sender::Player(id);
        if packet_id == serverbound::CHAT_COMMAND {
            let command = ChatCommandPacket::decode_payload(body)
                .map_err(|_| MALFORMED_CHAT)?
                .command;
            if is_illegal(&command) {
                self.remove_player_translated(id, ILLEGAL_CHAT);
                return Ok(());
            }
            if self.needs_chat_key() && commands::message_argument(&command).is_some() {
                self.refuse_written(id, Refused::Command);
            } else {
                self.run_command(sender, &command);
            }
        } else {
            let packet =
                SignedChatCommandPacket::decode_payload(body).map_err(|_| MALFORMED_CHAT)?;
            if is_illegal(&packet.command) {
                self.remove_player_translated(id, ILLEGAL_CHAT);
                return Ok(());
            }
            let Some(seen) = self.seen_by(id, &packet.last_seen) else {
                return Ok(());
            };
            match self.check_command(id, &packet, &seen) {
                Ok(Some(signed)) if self.may_say(sender, &packet.command) => {
                    self.say_signed(id, &packet, &signed);
                }
                Ok(_) => self.run_command(sender, &packet.command),
                Err(refused) => self.refuse_written(id, refused),
            }
        }
        let limit = self.config.command_spam_threshold_seconds;
        self.stop_spam(id, limit, |player| &mut player.command_spam);
        Ok(())
    }

    /// Whether this command line is a `/say` that its sender may use.
    fn may_say(&self, sender: Sender, line: &str) -> bool {
        commands::parse(line).is_ok_and(|command| {
            matches!(command, Command::Say(_))
                && required_level(command.name())
                    .is_some_and(|needed| self.level_of(sender) >= needed)
        })
    }

    /// `/say` with a signature, which only holds for the text as it was typed.
    fn say_signed(&mut self, id: ConnectionId, packet: &SignedChatCommandPacket, signed: &Signed) {
        let (Some(player), Some((_, text))) = (
            self.players.get(&id),
            commands::message_argument(&packet.command),
        ) else {
            return;
        };
        let profile = player.profile.clone();
        log::event(
            "command",
            &[("sender", &profile.name), ("command", &packet.command)],
        );
        let written = Written {
            text,
            timestamp: packet.timestamp,
            salt: packet.salt,
            signature: Some(&signed.signature),
            seen: &signed.seen,
        };
        self.send_written(&profile, SAY, &written, Some(signed));
    }

    /// The permission level a sender has.
    pub(super) fn level_of(&self, sender: Sender) -> u8 {
        match sender {
            Sender::Console => MAX_LEVEL,
            Sender::Player(id) => self
                .players
                .get(&id)
                .map_or(0, |player| self.ops.level(&player.profile.uuid)),
        }
    }

    /// The name a sender goes by.
    pub(super) fn name_of(&self, sender: Sender) -> String {
        match sender {
            Sender::Console => CONSOLE_NAME.to_owned(),
            Sender::Player(id) => self
                .players
                .get(&id)
                .map_or_else(String::new, |player| player.profile.name.clone()),
        }
    }

    /// Checks permission, parses and runs one command line, replying to the
    /// sender.
    pub(super) fn run_command(&mut self, sender: Sender, line: &str) {
        let line = line.strip_prefix('/').unwrap_or(line).trim();
        log::event(
            "command",
            &[("sender", &self.name_of(sender)), ("command", &line)],
        );
        self.dispatch(sender, line);
    }

    /// Runs a logged command line, unless it first has to be known who a
    /// player name belongs to; then it runs again when the answer is there.
    fn dispatch(&mut self, sender: Sender, line: &str) {
        let parsed = commands::parse(line);
        let level = self.level_of(sender);
        let reply = match parsed {
            Ok(command) => {
                // The parsed command decides, not the text: any difference
                // between how the two are read would be a way around the check.
                let name = command.name();
                // A command missing from the table is refused, never open.
                if required_level(name).is_none_or(|needed| level < needed) {
                    no_permission(name)
                } else if let Some(name) = self.profile_to_look_up(&command) {
                    let queued = self.profiles.look_up(Request {
                        sender,
                        line: line.to_owned(),
                        name,
                    });
                    if queued {
                        return;
                    }
                    "Too many players are being looked up; try again in a moment".to_owned()
                } else {
                    match self.execute(sender, command) {
                        Ok(text) | Err(text) => text,
                    }
                }
            }
            Err(text) => {
                // Nothing runs here; the check only keeps the usage of a
                // command from those who may not use it.
                let name = line.split_whitespace().next().unwrap_or_default();
                match required_level(name) {
                    Some(needed) if level < needed => no_permission(name),
                    _ => text,
                }
            }
        };
        self.reply(sender, &reply);
    }

    /// Runs the command that waited for this answer. Permission is checked
    /// again, since the sender may have lost it or left in the meantime.
    pub(super) fn profile_looked_up(&mut self, answer: Answer) {
        let Answer { request, account } = answer;
        if let Sender::Player(id) = request.sender
            && !self.players.contains_key(&id)
        {
            // Nobody is left to tell, so the log says that it did not happen.
            log::event(
                "command_dropped",
                &[("command", &request.line), ("reason", &"the sender left")],
            );
            return;
        }
        match account {
            Ok(Some(account)) => {
                self.profiles.remember(account);
                self.dispatch(request.sender, &request.line);
            }
            Ok(None) => self.reply(request.sender, UNKNOWN_PLAYER),
            Err(error) => {
                log::event(
                    "profile_lookup_failed",
                    &[("name", &request.name), ("error", &error)],
                );
                self.reply(
                    request.sender,
                    "Could not look that player up at Mojang; nothing was changed",
                );
            }
        }
    }

    /// Sends `text` to the sender: system chat for a player, the log for the
    /// console. Several lines go out as several messages.
    pub(super) fn reply(&self, sender: Sender, text: &str) {
        match sender {
            Sender::Console => {
                for line in text.lines() {
                    log::event("console_reply", &[("text", &line)]);
                }
            }
            Sender::Player(id) => {
                if let Some(player) = self.players.get(&id) {
                    for line in text.lines() {
                        if let Some(packet) = system_message(line) {
                            player.tell(packet);
                        }
                    }
                }
            }
        }
    }

    /// Shows a System Chat Message to every player who wants to see those.
    pub(super) fn tell_all(&self, message: Packet) {
        self.broadcast_to(message, |player| player.chat_mode.shows_system());
    }

    /// Sends one packet to every player.
    pub(super) fn broadcast(&self, packet: Packet) {
        self.broadcast_to(packet, |_| true);
    }

    /// Sends one packet to every player who `wants` it.
    pub(super) fn broadcast_to(&self, packet: Packet, wants: impl Fn(&Player) -> bool) {
        let shared = Arc::new(packet);
        for player in self.players.values().filter(|player| wants(player)) {
            player.handle.send(Outgoing::Shared(Arc::clone(&shared)));
        }
    }

    /// Tells a player's client its permission level and the commands that come
    /// with it, which it uses to decide what it offers (vanilla sends this on join and on op/deop).
    pub(super) fn send_permission_level(&self, id: ConnectionId) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let level = self.ops.level(&player.profile.uuid).min(MAX_LEVEL);
        let mut body = player.entity_id.to_be_bytes().to_vec();
        body.push(OP_LEVEL_STATUS_BASE + level);
        player.handle.send(Outgoing::Packet(Packet {
            id: clientbound::ENTITY_EVENT,
            body,
        }));
        player
            .handle
            .send(Outgoing::Packet(super::command_tree::commands_packet(
                level,
            )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_signs_and_control_characters_are_illegal() {
        assert!(!is_illegal("hello, world! ☃"));
        assert!(is_illegal("§cred"));
        assert!(is_illegal("line\nbreak"));
        assert!(is_illegal("del\u{7f}"));
    }

    #[test]
    fn system_messages_carry_the_system_chat_id_without_it_in_the_body() {
        let packet = system_message("hi").expect("packet");
        assert_eq!(packet.id, clientbound::SYSTEM_CHAT);
        let decoded = SystemChatMessagePacket::decode_payload(&packet.body).expect("decode");
        assert!(!decoded.overlay);
    }
}
