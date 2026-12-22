//! Visible players: a player and the players who see them get the player's
//! entity data (sneaking flag, pose, health, main arm, skin layers), arm
//! swings, and held items and worn armour.
//!
//! Why: multiplayer feels static when remote players stand upright with empty
//! hands, bare heads and default skin layers; every piece of visible player
//! state must stay synchronized both live and for late-joining viewers.
//!
//! Measured on the official Java 26.3 server (docs/PROVENANCE.md):
//! - `Set Entity Data` (101) carries only the entries that changed, in index
//!   order, to the player and to everyone who sees them; a player who comes
//!   into view, and the player itself at join, get every entry that differs
//!   from its default. Entries: index 0 entity flags (Byte, `0x01`
//!   burning, `0x02` crouching), 1 air (VarInt), 6 pose (Pose: 0 standing, 5
//!   crouching), 7 how frozen (VarInt), 9 health (Float),
//!   15 main arm (HumanoidArm: 0 left, 1 right), 16 skin parts (Byte).
//! - The crouching flag changes when the input arrives; the pose follows on
//!   the next tick and stays standing while flying.
//! - `Swing Animation` (123): `entity_id`, `hand`, `type`, `duration`, from
//!   the held item's `attack_animation` (on `punch`) or `interact_animation`
//!   (when a block use or placement succeeds) component. Never sent to the
//!   swinging player. A successful use sends it twice in the same tick.
//! - `Set Equipment` (104): `entity_id` and `(slot | 0x80 if more, Slot)`
//!   pairs; at spawn only non-empty slots, live every changed slot.
//!
//! Done: everything above, live and for players who come into view later.
//! TODO: the sprinting, swimming and gliding flags and their poses; the hurt
//! and death animations, and taking a dead player out of view; the text
//! filtering and server listing choices of `Client Information`, which are
//! read and ignored.
//!
//! Sources: packet captures from the official Java 26.3 server; entry
//! defaults from minecraft.wiki `Java Edition protocol/Entity metadata`.

use std::sync::Arc;

use super::{Game, Player, reason};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::net::login::{MAIN_HAND_RIGHT, parse_client_settings};
use crate::protocol::ids::{DynamicRegistryIds, ProtocolIds};
use crate::protocol::slot::encode_slot;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::items::SwingAnimation;
use crate::storage::players::FULL_AIR;
use crate::world::inventory::{
    CHEST_SLOT, FEET_SLOT, HEAD_SLOT, LEGS_SLOT, OFF_HAND_SLOT, PlayerInventory,
};

/// Entity data indices and serializer ids of a player on Java 26.3.
pub(super) const META_ENTITY_FLAGS: u8 = 0;
const META_AIR: u8 = 1;
const META_POSE: u8 = 6;
pub(super) const META_FROZEN: u8 = 7;
const META_HEALTH: u8 = 9;
const META_MAIN_HAND: u8 = 15;
const META_SKIN_PARTS: u8 = 16;
pub(super) const TYPE_BYTE: u8 = 0;
pub(super) const TYPE_VARINT: u8 = 1;
const TYPE_FLOAT: u8 = 3;
const TYPE_POSE: u8 = 20;
const TYPE_HUMANOID_ARM: u8 = 42;
const META_END: u8 = 0xFF;

/// Entity flags bits of a burning and of a crouching entity.
pub(super) const FLAG_ON_FIRE: u8 = 0x01;
const FLAG_CROUCHING: u8 = 0x02;
/// Pose ids.
pub(super) const POSE_STANDING: u8 = 0;
const POSE_CROUCHING: u8 = 5;

/// Entity Event `55`: swap the main and off hand items visually.
const ENTITY_EVENT_SWAP_HANDS: u8 = 55;
/// Swing packets a successful block use or placement sends (measured).
const USE_SWING_PACKETS: usize = 2;

/// Visible equipment slots in `Set Equipment` order.
pub const EQUIPMENT_SLOTS: usize = 6;
const EQUIPMENT_CONTINUE_BIT: u8 = 0x80;

/// The hand a swing or use is made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Main,
    Off,
}

impl Hand {
    /// The protocol's hand value (`0` main, `1` off); `None` otherwise.
    pub fn from_protocol(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Main),
            1 => Some(Self::Off),
            _ => None,
        }
    }

    fn protocol(self) -> u32 {
        match self {
            Self::Main => 0,
            Self::Off => 1,
        }
    }
}

/// The entity data entries of a player that clients draw.
#[derive(Debug, Clone, Copy)]
pub struct PlayerEntityData {
    flags: u8,
    air: i32,
    pose: u8,
    frozen: i32,
    health: f32,
    main_hand: u8,
    skin_parts: u8,
}

impl PlayerEntityData {
    /// Each entry's default value (minecraft.wiki entity metadata); entries
    /// equal to it are left out when a player is first sent.
    pub const DEFAULTS: Self = Self {
        flags: 0,
        air: FULL_AIR,
        pose: POSE_STANDING,
        frozen: 0,
        health: 1.0,
        main_hand: MAIN_HAND_RIGHT,
        skin_parts: 0,
    };

    /// The entries of `player` now.
    pub fn of(player: &Player) -> Self {
        Self {
            flags: entity_flags(player),
            air: player.health.exposure.air,
            pose: player.pose,
            frozen: player.health.exposure.frozen,
            health: player.health.health.max(0.0),
            main_hand: player.main_hand,
            skin_parts: player.skin_parts,
        }
    }

    /// `Set Entity Data` with the entries that differ from `base`, in index
    /// order; `None` when none differ.
    pub fn changes_from(&self, base: &Self, entity_id: i32) -> Option<Packet> {
        let mut body = Vec::with_capacity(24);
        put_varint(entity_id as u32, &mut body);
        let start = body.len();
        if self.flags != base.flags {
            body.extend([META_ENTITY_FLAGS, TYPE_BYTE, self.flags]);
        }
        if self.air != base.air {
            body.extend([META_AIR, TYPE_VARINT]);
            put_varint(self.air as u32, &mut body);
        }
        if self.pose != base.pose {
            body.extend([META_POSE, TYPE_POSE]);
            put_varint(u32::from(self.pose), &mut body);
        }
        if self.frozen != base.frozen {
            body.extend([META_FROZEN, TYPE_VARINT]);
            put_varint(self.frozen as u32, &mut body);
        }
        if self.health.to_bits() != base.health.to_bits() {
            body.extend([META_HEALTH, TYPE_FLOAT]);
            body.extend(self.health.to_be_bytes());
        }
        if self.main_hand != base.main_hand {
            body.extend([META_MAIN_HAND, TYPE_HUMANOID_ARM]);
            put_varint(u32::from(self.main_hand), &mut body);
        }
        if self.skin_parts != base.skin_parts {
            body.extend([META_SKIN_PARTS, TYPE_BYTE, self.skin_parts]);
        }
        if body.len() == start {
            return None;
        }
        body.push(META_END);
        Some(Packet {
            id: clientbound::SET_ENTITY_DATA,
            body,
        })
    }
}

/// The entity flags byte of `player`. Every flag RustMC tracks is set here,
/// so that sending one change never clears another.
fn entity_flags(player: &Player) -> u8 {
    let crouching = if player.sneaking { FLAG_CROUCHING } else { 0 };
    let burning = if player.health.exposure.fire > 0 {
        FLAG_ON_FIRE
    } else {
        0
    };
    crouching | burning
}

/// The pose `player` takes on the next tick: crouching while sneaking on
/// foot, standing otherwise (official 26.3 keeps flying players standing).
fn next_pose(player: &Player) -> u8 {
    if player.sneaking && !player.flying {
        POSE_CROUCHING
    } else {
        POSE_STANDING
    }
}

/// The six visible equipment slots, in `Set Equipment` order, by reference.
fn equipment_refs(inventory: &PlayerInventory) -> [Option<&ItemStack>; EQUIPMENT_SLOTS] {
    [
        inventory.held_item(),
        inventory.get_slot(OFF_HAND_SLOT),
        inventory.get_slot(FEET_SLOT),
        inventory.get_slot(LEGS_SLOT),
        inventory.get_slot(CHEST_SLOT),
        inventory.get_slot(HEAD_SLOT),
    ]
}

/// The six visible equipment slots, owned, as last sent to viewers.
pub(super) fn visible_equipment(
    inventory: &PlayerInventory,
) -> [Option<ItemStack>; EQUIPMENT_SLOTS] {
    equipment_refs(inventory).map(|stack| stack.cloned())
}

/// Encodes `Swing Animation` (123).
pub fn swing_animation_packet(entity_id: i32, hand: Hand, animation: SwingAnimation) -> Packet {
    let mut body = Vec::with_capacity(8);
    put_varint(entity_id as u32, &mut body);
    put_varint(hand.protocol(), &mut body);
    put_varint(animation.kind, &mut body);
    put_varint(animation.duration, &mut body);
    Packet {
        id: clientbound::SWING_ANIMATION,
        body,
    }
}

/// One entry of `Set Equipment`: the slot and what it now holds. `None`
/// empties the slot, which only happens live: a player who comes into view
/// starts with empty slots, so only filled ones are sent then.
pub type EquipmentEntry = (u8, Option<ItemStack>);

/// Encodes `Set Equipment` (104); `None` when `entries` is empty or an item
/// cannot be encoded.
pub fn set_equipment_packet(
    entity_id: i32,
    entries: &[EquipmentEntry],
    ids: &ProtocolIds,
    dynamic: &DynamicRegistryIds,
) -> Option<Packet> {
    if entries.is_empty() {
        return None;
    }
    let mut body = Vec::new();
    put_varint(entity_id as u32, &mut body);
    for (index, (slot, stack)) in entries.iter().enumerate() {
        let mut marker = *slot;
        if index + 1 < entries.len() {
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
    /// Sends `packet` about `entity_id` to everyone who sees it, and to the
    /// player itself when `to_self`.
    fn send_about(&self, actor: ConnectionId, entity_id: i32, packet: &Arc<Packet>, to_self: bool) {
        for (&viewer_id, viewer) in &self.players {
            let receives = if viewer_id == actor {
                to_self
            } else {
                viewer.seen.contains(&entity_id)
            };
            if receives {
                viewer.handle.send(Outgoing::Shared(Arc::clone(packet)));
            }
        }
    }

    /// What a viewer needs when `player` comes into view: its entity data as
    /// the other viewers have it, its non-empty equipment, and its eating
    /// pose. A change still on its way reaches everyone with the next sync.
    pub(super) fn appearance_packets(&self, player: &Player) -> Vec<Packet> {
        let mut packets = Vec::new();
        if let Some(data) = player
            .synced
            .changes_from(&PlayerEntityData::DEFAULTS, player.entity_id)
        {
            packets.push(data);
        }
        let worn: Vec<EquipmentEntry> = equipment_refs(&player.inventory)
            .into_iter()
            .enumerate()
            .filter_map(|(slot, stack)| Some((slot as u8, Some(stack?.clone()))))
            .collect();
        if let Some(equipment) =
            set_equipment_packet(player.entity_id, &worn, &self.ids, &self.dynamic_ids)
        {
            packets.push(equipment);
        }
        if let Some(consuming) = &player.consuming {
            packets.push(super::eating::hand_active_metadata_packet(
                player.entity_id,
                true,
                consuming.hand == 1,
            ));
        }
        packets
    }

    /// Sends a player their own entity data whole, as official 26.3 does
    /// after a join and after a respawn, where the client starts with a new
    /// player. The per-tick sync goes on from what viewers were last sent.
    pub(super) fn send_own_entity_data(&self, id: ConnectionId) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let now = PlayerEntityData::of(player);
        if let Some(packet) = now.changes_from(&PlayerEntityData::DEFAULTS, player.entity_id) {
            player.handle.send(Outgoing::Packet(packet));
        }
    }

    /// Sends each player's changed entity data to them and to their viewers,
    /// then moves every pose on, so a pose change follows its cause by one
    /// tick as on the official server.
    pub(super) fn sync_entity_data(&mut self) {
        let mut changes: Vec<(ConnectionId, i32, Arc<Packet>)> = Vec::new();
        for (&id, player) in &mut self.players {
            let now = PlayerEntityData::of(player);
            if let Some(packet) = now.changes_from(&player.synced, player.entity_id) {
                changes.push((id, player.entity_id, Arc::new(packet)));
            }
            player.synced = now;
            player.pose = next_pose(player);
        }
        for (id, entity_id, packet) in changes {
            self.send_about(id, entity_id, &packet, true);
        }
    }

    /// Broadcasts the swing of an attack or punch with the main hand item.
    fn broadcast_attack_swing(&self, id: ConnectionId) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let held = player.inventory.held_item().map(ItemStack::item);
        let animation = self.items.attack_animation(held);
        let packet = Arc::new(swing_animation_packet(
            player.entity_id,
            Hand::Main,
            animation,
        ));
        self.send_about(id, player.entity_id, &packet, false);
    }

    /// Broadcasts the swing of a block use or placement that succeeded with
    /// `hand`.
    pub(super) fn broadcast_use_swing(&self, id: ConnectionId, hand: Hand) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let stack = match hand {
            Hand::Main => player.inventory.held_item(),
            Hand::Off => player.inventory.get_slot(OFF_HAND_SLOT),
        };
        let animation = self.items.interact_animation(stack.map(ItemStack::item));
        let packet = Arc::new(swing_animation_packet(player.entity_id, hand, animation));
        for _ in 0..USE_SWING_PACKETS {
            self.send_about(id, player.entity_id, &packet, false);
        }
    }

    /// Broadcasts Entity Event 55 (swap hands) to viewers after swapping
    /// hands, as official 26.3 does instead of resending equipment.
    pub(super) fn broadcast_swap_hands(&self, actor_id: ConnectionId, entity_id: i32) {
        let mut body = Vec::with_capacity(5);
        body.extend(entity_id.to_be_bytes());
        body.push(ENTITY_EVENT_SWAP_HANDS);
        let packet = Arc::new(Packet {
            id: clientbound::ENTITY_EVENT,
            body,
        });
        self.send_about(actor_id, entity_id, &packet, false);
    }

    /// Handles `punch` (46): the body is empty (official 26.3 disconnects a
    /// client that sends more); the main hand swings.
    pub(super) fn punch(&mut self, id: ConnectionId, body: &[u8]) -> Result<(), &'static str> {
        if !body.is_empty() {
            return Err(reason::BAD_PACKET);
        }
        self.broadcast_attack_swing(id);
        Ok(())
    }

    /// Handles play-phase `client_information` (14): records the skin
    /// layers, main arm and chat setting; the next tick's sync sends what others
    /// can see of them.
    pub(super) fn client_information(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let settings = parse_client_settings(body).map_err(|_| reason::BAD_PACKET)?;
        if let Some(player) = self.players.get_mut(&id) {
            player.skin_parts = settings.skin_parts;
            player.main_hand = settings.main_hand;
            player.chat_mode = settings.chat_mode;
        }
        Ok(())
    }

    /// Sends `Set Equipment` to viewers for every slot that changed since
    /// the last one sent. Only changed stacks are copied; when a packet
    /// cannot be encoded the snapshot stays, so the change is tried again.
    pub(super) fn sync_equipment(&mut self) {
        let mut updates: Vec<(ConnectionId, i32, Arc<Packet>)> = Vec::new();
        for (&id, player) in &mut self.players {
            let changed: Vec<EquipmentEntry> = equipment_refs(&player.inventory)
                .into_iter()
                .zip(&player.last_equipment)
                .enumerate()
                .filter(|(_, (now, sent))| *now != sent.as_ref())
                .map(|(slot, (now, _))| (slot as u8, now.cloned()))
                .collect();
            let Some(packet) =
                set_equipment_packet(player.entity_id, &changed, &self.ids, &self.dynamic_ids)
            else {
                continue;
            };
            for (slot, stack) in changed {
                player.last_equipment[usize::from(slot)] = stack;
            }
            updates.push((id, player.entity_id, Arc::new(packet)));
        }
        for (actor_id, entity_id, packet) in updates {
            self.send_about(actor_id, entity_id, &packet, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: PlayerEntityData = PlayerEntityData {
        flags: FLAG_CROUCHING,
        air: FULL_AIR,
        pose: POSE_CROUCHING,
        frozen: 0,
        health: 15.0,
        main_hand: 0,
        skin_parts: 0x05,
    };

    #[test]
    fn entity_data_sends_only_changed_entries_in_index_order() {
        // Official 26.3, entity 1: join (health 20, skins 0x7f).
        let joined = PlayerEntityData {
            health: 20.0,
            skin_parts: 0x7f,
            ..PlayerEntityData::DEFAULTS
        };
        assert_eq!(
            joined
                .changes_from(&PlayerEntityData::DEFAULTS, 1)
                .expect("join")
                .body,
            [
                0x01, 0x09, 0x03, 0x41, 0xa0, 0x00, 0x00, 0x10, 0x00, 0x7f, 0xff
            ]
        );
        // Sneaking: the flag alone, then the pose alone a tick later.
        let flag = PlayerEntityData {
            flags: FLAG_CROUCHING,
            ..joined
        };
        assert_eq!(
            flag.changes_from(&joined, 1).expect("flag").body,
            [0x01, 0x00, 0x00, 0x02, 0xff]
        );
        let pose = PlayerEntityData {
            pose: POSE_CROUCHING,
            ..flag
        };
        assert_eq!(
            pose.changes_from(&flag, 1).expect("pose").body,
            [0x01, 0x06, 0x14, 0x05, 0xff]
        );
        // Left arm and skins 0x05 in one Client Information: both entries.
        let info = PlayerEntityData {
            main_hand: 0,
            skin_parts: 0x05,
            ..joined
        };
        assert_eq!(
            info.changes_from(&joined, 1).expect("info").body,
            [0x01, 0x0f, 0x2a, 0x00, 0x10, 0x00, 0x05, 0xff]
        );
        // Damage to 17: the health entry alone.
        let hurt = PlayerEntityData {
            health: 17.0,
            ..joined
        };
        assert_eq!(
            hurt.changes_from(&joined, 1).expect("hurt").body,
            [0x01, 0x09, 0x03, 0x41, 0x88, 0x00, 0x00, 0xff]
        );
        // The first tick in powder snow: the frost alone.
        let cold = PlayerEntityData {
            frozen: 1,
            ..joined
        };
        assert_eq!(
            cold.changes_from(&joined, 1).expect("cold").body,
            [0x01, 0x07, 0x01, 0x01, 0xff]
        );
        assert!(joined.changes_from(&joined, 1).is_none());
        // Every entry differing: all five, in index order.
        assert_eq!(
            ALL.changes_from(&PlayerEntityData::DEFAULTS, 1)
                .expect("all")
                .body,
            [
                0x01, 0x00, 0x00, 0x02, 0x06, 0x14, 0x05, 0x09, 0x03, 0x41, 0x70, 0x00, 0x00, 0x0f,
                0x2a, 0x00, 0x10, 0x00, 0x05, 0xff
            ]
        );
    }

    #[test]
    fn swing_packets_carry_the_items_animation() {
        // Official 26.3 for entity 1: empty hand, then a wooden spear.
        assert_eq!(
            swing_animation_packet(1, Hand::Main, SwingAnimation::DEFAULT).body,
            [0x01, 0x00, 0x01, 0x06]
        );
        let spear = SwingAnimation {
            kind: 2,
            duration: 13,
        };
        assert_eq!(
            swing_animation_packet(1, Hand::Main, spear).body,
            [0x01, 0x00, 0x02, 0x0d]
        );
        assert_eq!(
            swing_animation_packet(1, Hand::Off, SwingAnimation::DEFAULT).body,
            [0x01, 0x01, 0x01, 0x06]
        );
        assert_eq!(Hand::from_protocol(2), None);
    }

    #[test]
    fn set_equipment_matches_official_26_3_bytes() {
        let ids = ProtocolIds::default();
        let dynamic = DynamicRegistryIds::default();
        // Official 26.3, entity 1: main hand cleared -> 01 00 00.
        let packet = set_equipment_packet(1, &[(0, None)], &ids, &dynamic).expect("packet");
        assert_eq!(packet.id, clientbound::SET_EQUIPMENT);
        assert_eq!(packet.body, [0x01, 0x00, 0x00]);
        // Two slots: the first carries the continue bit.
        let packet =
            set_equipment_packet(1, &[(0, None), (5, None)], &ids, &dynamic).expect("packet");
        assert_eq!(packet.body, [0x01, 0x80, 0x00, 0x05, 0x00]);
        assert!(set_equipment_packet(1, &[], &ids, &dynamic).is_none());
    }
}
