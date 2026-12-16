//! How fast a player walks and flies: the `/speed` command.
//!
//! Why: crossing terrain quickly is the practical way to look at a lot of
//! it and to load chunks at a high rate with an ordinary client.
//! Done: a multiplier per player for walking and flying, applied with the
//! two packets vanilla clients already obey, kept through a game mode change
//! and a respawn, with the move limit raised to match.
//! Not done: saving the multiplier (it ends when the player leaves);
//! swimming, boats and elytra. `/speed` is RustMC's own command, vanilla has
//! none.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Update
//! Attributes, Player Abilities), `Attribute` (a player's `movement_speed`
//! is 0.1 by default).

use super::Game;
use super::movement::MAX_MOVE;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::{DEFAULT_MOVEMENT_SPEED, abilities};

/// The multiplier of a player nobody has sped up or slowed down.
pub const NORMAL_SPEED: f32 = 1.0;
/// Smallest and largest multiplier `/speed` accepts; RustMC policy.
pub const SPEED_RANGE: std::ops::RangeInclusive<f32> = 0.1..=20.0;
/// The attribute that sets walking speed.
pub const MOVEMENT_SPEED: &str = "minecraft:movement_speed";

/// Update Attributes with only the walking speed, without modifiers.
pub(super) fn walking_speed(entity_id: i32, attribute: u32, speed: f32) -> Packet {
    let mut body = Vec::new();
    put_varint(entity_id as u32, &mut body);
    put_varint(1, &mut body);
    put_varint(attribute, &mut body);
    body.extend(f64::from(DEFAULT_MOVEMENT_SPEED * speed).to_be_bytes());
    put_varint(0, &mut body);
    Packet {
        id: clientbound::UPDATE_ATTRIBUTES,
        body,
    }
}

/// The longest move accepted in one packet at this speed. Slow players keep
/// the normal limit: falling does not depend on the multiplier.
pub(super) fn max_move(speed: f32) -> f64 {
    MAX_MOVE * f64::from(speed.max(NORMAL_SPEED))
}

impl Game {
    /// Changes a player's multiplier and tells their client.
    pub(super) fn set_speed(&mut self, id: ConnectionId, speed: f32) {
        if let Some(player) = self.players.get_mut(&id) {
            player.speed = speed;
        }
        self.send_speed(id);
    }

    /// Sends the walking and flying speed the player has now.
    pub(super) fn send_speed(&self, id: ConnectionId) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        if let Some(attribute) = self.ids.attribute_id(MOVEMENT_SPEED) {
            player.handle.send(Outgoing::Packet(walking_speed(
                player.entity_id,
                attribute,
                player.speed,
            )));
        }
        player.handle.send(Outgoing::Packet(abilities(
            player.game_mode,
            player.flying,
            player.speed,
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_speed_is_one_attribute_without_modifiers() {
        let packet = walking_speed(300, 26, 20.0);
        let mut expected = vec![0xac, 0x02, 1, 26];
        expected.extend(2.0f64.to_be_bytes());
        expected.push(0);
        assert_eq!(packet.id, clientbound::UPDATE_ATTRIBUTES);
        assert_eq!(packet.body, expected);
    }

    #[test]
    fn the_move_limit_grows_with_speed_and_never_shrinks() {
        assert_eq!(max_move(20.0), 20.0 * MAX_MOVE);
        assert_eq!(max_move(NORMAL_SPEED), MAX_MOVE);
        assert_eq!(max_move(0.5), MAX_MOVE);
    }
}
