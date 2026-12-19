//! Visible players: onlookers see other players sneak, swing their arms, hold
//! items, wear armor, and display their chosen skin layers and dominant hand.
//!
//! Why: multiplayer feels static when remote players stand upright with empty
//! hands, bare heads and default skin layers; every piece of visible player
//! state must stay synchronized both live and for late-joining viewers.
//!
//! Measured wire formats (official Java 26.3, docs/PROVENANCE.md):
//! - `Set Entity Data` (clientbound packet 101):
//!   - Index `0`, type `0` (Byte): entity flags (`0x02` = crouching).
//!   - Index `6`, type `20` (`0x14`, Pose): `0` = Standing, `5` = Crouching.
//!   - Index `15` (`0x0f`), type `42` (`0x2a`, HumanoidArm): `0` = Left, `1` = Right.
//!   - Index `16` (`0x10`), type `0` (Byte): `displayed_skin_parts` bitmask (`0x00..=0x7f`).
//!   - List ends with `0xFF`.
//! - `Swing Animation` (clientbound packet 123):
//!   - `entity_id: VarInt`, `hand: VarInt` (`0` mainhand, `1` offhand),
//!     `swing_type: VarInt` (`1`), `duration: VarInt` (`6`).
//!   - Triggered by `serverbound::PUNCH` (packet 46, empty payload) for main
//!     hand, and by block placement/interaction (`Use Item On`) for the used hand.
//! - `Set Equipment` (clientbound packet 104):
//!   - `entity_id: VarInt`, followed by 1..=6 `(slot_byte, Slot)` pairs where
//!     `slot_byte = slot_id | 0x80` on all entries except the last.
//!   - Slot IDs: `0` mainhand, `1` offhand, `2` feet, `3` legs, `4` chest, `5` head.
//!   - On initial spawn to a viewer, only non-empty slots are sent; on live
//!     updates, every changed slot (including cleared slots encoded as `0`) is sent.
//!
//! Done: sneaking flags & pose, arm swing (`PUNCH` and `Use Item On`), live
//! and initial-spawn held items & worn armor (`Set Equipment`), and skin
//! layers + main hand from configuration and play `Client Information`.
//!
//! Not done: sprinting/swimming/gliding entity flags, hurt/death animations,
//! and custom player capes/textures beyond the profile properties already sent
//! in `Player Info Update`.
//!
//! Sources: direct packet captures from the official Java 26.3 server
//! (docs/PROVENANCE.md); minecraft.wiki `Java Edition protocol/Entity metadata`,
//! `Java Edition protocol/Packets` (`Set Entity Data`, `Set Equipment`,
//! `Client Information`).

use std::sync::Arc;

use super::{Game, Player, reason};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::net::login::parse_client_settings;
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::world::inventory::{CHEST_SLOT, FEET_SLOT, HEAD_SLOT, LEGS_SLOT, OFF_HAND_SLOT};

/// Entity metadata indices and serializer IDs measured on Java 26.3.
const META_ENTITY_FLAGS: u8 = 0;
const META_POSE: u8 = 6;
const META_MAIN_HAND: u8 = 15;
const META_SKIN_PARTS: u8 = 16;

const TYPE_BYTE: u8 = 0;
const TYPE_POSE: u8 = 20;
const TYPE_HUMANOID_ARM: u8 = 42;
const META_END: u8 = 0xFF;

const FLAG_CROUCHING: u8 = 0x02;
const POSE_STANDING: u8 = 0;
const POSE_CROUCHING: u8 = 5;

/// Measured `Swing Animation` (packet 123) defaults on Java 26.3.
const SWING_TYPE_WHACK: u32 = 1;
const SWING_DURATION_TICKS: u32 = 6;
/// Entity Event `55` (`0x37`): swap mainhand and offhand items visually.
const ENTITY_EVENT_SWAP_HANDS: u8 = 55;

/// Visible equipment slot order (`Set Equipment` protocol slot IDs 0..=5).
pub const EQUIPMENT_SLOTS: usize = 6;
const EQUIPMENT_CONTINUE_BIT: u8 = 0x80;

/// Extracts the 6 visible equipment slots `[mainhand, offhand, feet, legs, chest, head]`.
pub(super) fn visible_equipment(player: &Player) -> [Option<ItemStack>; EQUIPMENT_SLOTS] {
    let inv = &player.inventory;
    [
        inv.held_item().cloned(),
        inv.get_slot(OFF_HAND_SLOT).cloned(),
        inv.get_slot(FEET_SLOT).cloned(),
        inv.get_slot(LEGS_SLOT).cloned(),
        inv.get_slot(CHEST_SLOT).cloned(),
        inv.get_slot(HEAD_SLOT).cloned(),
    ]
}

/// Encodes `Set Entity Data` (101) for crouching flags (index 0) and Pose (index 6).
pub fn sneak_metadata_packet(entity_id: i32, sneaking: bool) -> Packet {
    let mut body = Vec::with_capacity(12);
    put_varint(entity_id as u32, &mut body);
    body.push(META_ENTITY_FLAGS);
    body.push(TYPE_BYTE);
    body.push(if sneaking { FLAG_CROUCHING } else { 0 });
    body.push(META_POSE);
    body.push(TYPE_POSE);
    body.push(if sneaking {
        POSE_CROUCHING
    } else {
        POSE_STANDING
    });
    body.push(META_END);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

/// Encodes `Set Entity Data` (101) for main hand (index 15) and skin layers (index 16).
pub fn skin_metadata_packet(entity_id: i32, main_hand: u8, skin_parts: u8) -> Packet {
    let mut body = Vec::with_capacity(12);
    put_varint(entity_id as u32, &mut body);
    body.push(META_MAIN_HAND);
    body.push(TYPE_HUMANOID_ARM);
    body.push(if main_hand == 0 { 0 } else { 1 });
    body.push(META_SKIN_PARTS);
    body.push(TYPE_BYTE);
    body.push(skin_parts & 0x7F);
    body.push(META_END);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

/// Encodes the full initial `Set Entity Data` (101) sent when a remote player spawns.
/// Omits default `main_hand == 1` (Right), matching official 26.3's non-default spawn metadata.
pub fn spawn_metadata_packet(
    entity_id: i32,
    sneaking: bool,
    main_hand: u8,
    skin_parts: u8,
) -> Packet {
    let mut body = Vec::with_capacity(20);
    put_varint(entity_id as u32, &mut body);
    if sneaking {
        body.push(META_ENTITY_FLAGS);
        body.push(TYPE_BYTE);
        body.push(FLAG_CROUCHING);
        body.push(META_POSE);
        body.push(TYPE_POSE);
        body.push(POSE_CROUCHING);
    }
    if main_hand == 0 {
        body.push(META_MAIN_HAND);
        body.push(TYPE_HUMANOID_ARM);
        body.push(0);
    }
    let skin = skin_parts & 0x7F;
    if skin != 0 {
        body.push(META_SKIN_PARTS);
        body.push(TYPE_BYTE);
        body.push(skin);
    }
    body.push(META_END);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

/// Encodes `Swing Animation` (packet 123) for `hand` (`0` = main hand, `1` = offhand).
pub fn swing_animation_packet(entity_id: i32, hand: u8) -> Packet {
    let mut body = Vec::with_capacity(8);
    put_varint(entity_id as u32, &mut body);
    put_varint(u32::from(hand.min(1)), &mut body);
    put_varint(SWING_TYPE_WHACK, &mut body);
    put_varint(SWING_DURATION_TICKS, &mut body);
    Packet {
        id: clientbound::SWING_ANIMATION,
        body,
    }
}

/// Encodes `Set Equipment` (packet 104) for a non-empty list of `(slot_id, item)` pairs.
pub fn set_equipment_packet(
    entity_id: i32,
    entries: &[(u8, Option<ItemStack>)],
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
) -> Option<Packet> {
    if entries.is_empty() {
        return None;
    }
    let mut body = Vec::new();
    put_varint(entity_id as u32, &mut body);
    for (idx, (slot_id, stack)) in entries.iter().enumerate() {
        let mut marker = *slot_id & 0x7F;
        if idx + 1 < entries.len() {
            marker |= EQUIPMENT_CONTINUE_BIT;
        }
        body.push(marker);
        encode_slot(stack, ids, dynamic, &mut body).ok()?;
    }
    Some(Packet {
        id: clientbound::SET_EQUIPMENT,
        body,
    })
}

impl Game {
    /// Broadcasts sneaking flags and pose to viewers when `sneaking` changes.
    pub(super) fn broadcast_sneak(&self, actor_id: ConnectionId, entity_id: i32, sneaking: bool) {
        let packet = Arc::new(sneak_metadata_packet(entity_id, sneaking));
        for (&viewer_id, viewer) in &self.players {
            if viewer_id != actor_id && viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    /// Broadcasts arm swing (`Swing Animation` packet 123) to viewers.
    pub(super) fn broadcast_swing(&self, actor_id: ConnectionId, hand: u8) {
        let Some(entity_id) = self.players.get(&actor_id).map(|p| p.entity_id) else {
            return;
        };
        let packet = Arc::new(swing_animation_packet(entity_id, hand));
        for (&viewer_id, viewer) in &self.players {
            if viewer_id != actor_id && viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    /// Broadcasts Entity Event 55 (`SwapHands`) to viewers after swapping hands,
    /// matching official 26.3 (avoids redundant `Set Equipment` packets).
    pub(super) fn broadcast_swap_hands(&self, actor_id: ConnectionId, entity_id: i32) {
        let mut body = Vec::with_capacity(5);
        body.extend(entity_id.to_be_bytes());
        body.push(ENTITY_EVENT_SWAP_HANDS);
        let packet = Arc::new(Packet {
            id: clientbound::ENTITY_EVENT,
            body,
        });
        for (&viewer_id, viewer) in &self.players {
            if viewer_id != actor_id && viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    /// Handles `serverbound::PUNCH` (packet 46, empty payload): swings main hand.
    pub(super) fn punch(&mut self, id: ConnectionId, body: &[u8]) -> Result<(), &'static str> {
        if !body.is_empty() {
            return Err(reason::BAD_PACKET);
        }
        self.broadcast_swing(id, 0);
        Ok(())
    }

    /// Handles play-phase `serverbound::CLIENT_INFORMATION` (packet 14):
    /// updates skin layers and main hand, broadcasting to viewers if changed.
    pub(super) fn client_information(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let settings = parse_client_settings(body).map_err(|_| reason::BAD_PACKET)?;
        let changed = self.players.get_mut(&id).and_then(|player| {
            let diff =
                player.skin_parts != settings.skin_parts || player.main_hand != settings.main_hand;
            player.skin_parts = settings.skin_parts;
            player.main_hand = settings.main_hand;
            diff.then_some((player.entity_id, player.main_hand, player.skin_parts))
        });
        if let Some((entity_id, main_hand, skin_parts)) = changed {
            let packet = Arc::new(skin_metadata_packet(entity_id, main_hand, skin_parts));
            for (&viewer_id, viewer) in &self.players {
                if viewer_id == id || viewer.seen.contains(&entity_id) {
                    viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
                }
            }
        }
        Ok(())
    }

    /// Diffs every player's 6 visible equipment slots against their last
    /// broadcast snapshot and sends `Set Equipment` to viewers on any change.
    pub(super) fn sync_equipment(&mut self) {
        let mut updates: Vec<(ConnectionId, i32, Arc<Packet>)> = Vec::new();
        for (&id, player) in &mut self.players {
            let current = visible_equipment(player);
            let mut changed = Vec::new();
            for (slot_idx, (prev, now)) in
                player.last_equipment.iter().zip(current.iter()).enumerate()
            {
                if prev != now {
                    changed.push((slot_idx as u8, now.clone()));
                }
            }
            if !changed.is_empty() {
                player.last_equipment = current;
                if let Some(pkt) =
                    set_equipment_packet(player.entity_id, &changed, &self.ids, &self.dynamic_ids)
                {
                    updates.push((id, player.entity_id, Arc::new(pkt)));
                }
            }
        }
        for (actor_id, entity_id, packet) in updates {
            for (&viewer_id, viewer) in &self.players {
                if viewer_id != actor_id && viewer.seen.contains(&entity_id) {
                    viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sneak_skin_and_swing_packets_match_official_26_3_bytes() {
        // Measured on official 26.3 for entity_id = 6067 (varint b3 2f):
        // skin=0x35, main_hand=0 -> b32f 0f 2a 00 10 00 35 ff
        assert_eq!(
            skin_metadata_packet(6067, 0, 0x35).body,
            vec![0xb3, 0x2f, 0x0f, 0x2a, 0x00, 0x10, 0x00, 0x35, 0xff]
        );
        // sneak ON -> index 0 = 0x02, index 6 = pose 5
        assert_eq!(
            sneak_metadata_packet(6067, true).body,
            vec![0xb3, 0x2f, 0x00, 0x00, 0x02, 0x06, 0x14, 0x05, 0xff]
        );
        // sneak OFF -> index 0 = 0x00, index 6 = pose 0
        assert_eq!(
            sneak_metadata_packet(6067, false).body,
            vec![0xb3, 0x2f, 0x00, 0x00, 0x00, 0x06, 0x14, 0x00, 0xff]
        );
        // swing mainhand (eid=6128 = f0 2f) -> f02f 00 01 06
        assert_eq!(
            swing_animation_packet(6128, 0).body,
            vec![0xf0, 0x2f, 0x00, 0x01, 0x06]
        );
        // swing offhand (eid=6150 = 86 30) -> 8630 01 01 06
        assert_eq!(
            swing_animation_packet(6150, 1).body,
            vec![0x86, 0x30, 0x01, 0x01, 0x06]
        );
    }

    #[test]
    fn set_equipment_empty_slot_matches_official_26_3_bytes() {
        let ids = ProtocolIds::default();
        let dyn_ids = DynamicRegistryIds::default();
        // Measured on official 26.3 for eid=6107 (db 2f), mainhand cleared -> db2f 00 00
        let pkt = set_equipment_packet(6107, &[(0, None)], &ids, &dyn_ids).expect("pkt");
        assert_eq!(pkt.id, clientbound::SET_EQUIPMENT);
        assert_eq!(pkt.body, vec![0xdb, 0x2f, 0x00, 0x00]);
    }
}
