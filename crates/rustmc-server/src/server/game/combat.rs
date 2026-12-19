//! Combat mechanics: world difficulty, vanilla armor defense/toughness
//! reduction, shield blocking, entity-to-player damage with hurt immunity and
//! knockback, and PvP melee combat.
//!
//! Why: hostile monsters and player-vs-player fights need server-authoritative
//! damage mitigation, knockback, hurt animations, and difficulty scaling.
//! Done: `Difficulty` enum (`Peaceful/Easy/Normal/Hard`) with `Change Difficulty`
//! packet (`10`); full vanilla armor points + toughness formula; directional
//! shield blocking while sneaking with a shield; 10-tick player hurt immunity,
//! `Damage Event`, `Hurt Animation`, `Set Entity Motion` knockback, and PvP
//! `attack_player`.
//! Not done: attack cooldown sweep scaling, critical-hit jumping multiplier,
//! enchantments (Protection, Sharpness, Knockback), and armor durability wear.
//!
//! Sources: minecraft.wiki `Armor` (defense points, toughness, and damage
//! formula `damage * (1 - clamp(max(def/5, def - 4*damage/(tough+8)), 0, 20)/25)`),
//! `Difficulty`, `Shield`; `Change Difficulty` (`10`) and `Set Entity Motion`
//! (`103`) verified live on Official Java 26.3 (`docs/PROVENANCE.md`).

use std::sync::Arc;

use super::Game;
use super::animals::{ATTACK_REACH, weapon_damage};
use super::blocks::EYE_HEIGHT;
use super::health::{Cause, takes_damage};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::protocol::entity_spawn::velocity::put_velocity;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::world::inventory::{
    CHEST_SLOT, FEET_SLOT, HEAD_SLOT, LEGS_SLOT, OFF_HAND_SLOT, PlayerInventory,
};

/// Sneaking eye height in blocks.
const SNEAK_EYE_HEIGHT: f64 = 1.27;
/// Invulnerability ticks after a player takes entity damage.
pub const PLAYER_HURT_IMMUNITY_TICKS: u32 = 10;
/// Knockback impulse applied on melee hits.
const PVP_KNOCKBACK_HORIZ: f64 = 0.4;
const PVP_KNOCKBACK_VERT: f64 = 0.35;

/// World difficulty level matching vanilla wire values (`0..=3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Difficulty {
    Peaceful = 0,
    Easy = 1,
    #[default]
    Normal = 2,
    Hard = 3,
}

impl Difficulty {
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "peaceful" | "0" => Some(Self::Peaceful),
            "easy" | "1" => Some(Self::Easy),
            "normal" | "2" => Some(Self::Normal),
            "hard" | "3" => Some(Self::Hard),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Peaceful => "Peaceful",
            Self::Easy => "Easy",
            Self::Normal => "Normal",
            Self::Hard => "Hard",
        }
    }

    /// Encodes clientbound `Change Difficulty` (packet `10`): `difficulty: u8`, `locked: bool`.
    pub fn packet(self) -> Packet {
        Packet {
            id: clientbound::CHANGE_DIFFICULTY,
            body: vec![self as u8, 0],
        }
    }
}

/// Returns `(defense_points, armor_toughness)` for one armor piece.
pub fn armor_piece_stats(item: &str) -> (f32, f32) {
    match item {
        "minecraft:leather_helmet" | "minecraft:leather_boots" | "minecraft:golden_boots" => {
            (1.0, 0.0)
        }
        "minecraft:leather_leggings"
        | "minecraft:chainmail_helmet"
        | "minecraft:chainmail_boots"
        | "minecraft:iron_helmet"
        | "minecraft:iron_boots"
        | "minecraft:golden_helmet"
        | "minecraft:turtle_helmet" => (2.0, 0.0),
        "minecraft:leather_chestplate" | "minecraft:golden_leggings" => (3.0, 0.0),
        "minecraft:chainmail_leggings" => (4.0, 0.0),
        "minecraft:chainmail_chestplate"
        | "minecraft:iron_leggings"
        | "minecraft:golden_chestplate" => (5.0, 0.0),
        "minecraft:iron_chestplate" => (6.0, 0.0),
        "minecraft:diamond_helmet" | "minecraft:diamond_boots" => (3.0, 2.0),
        "minecraft:diamond_leggings" => (6.0, 2.0),
        "minecraft:diamond_chestplate" => (8.0, 2.0),
        "minecraft:netherite_helmet" | "minecraft:netherite_boots" => (3.0, 3.0),
        "minecraft:netherite_leggings" => (6.0, 3.0),
        "minecraft:netherite_chestplate" => (8.0, 3.0),
        _ => (0.0, 0.0),
    }
}

/// Sums `(defense_points, armor_toughness)` across all four worn armor slots.
pub fn worn_armor_stats(inventory: &PlayerInventory) -> (f32, f32) {
    let mut defense = 0.0;
    let mut toughness = 0.0;
    for slot in [HEAD_SLOT, CHEST_SLOT, LEGS_SLOT, FEET_SLOT] {
        if let Some(stack) = inventory.get_slot(slot) {
            let (d, t) = armor_piece_stats(stack.item());
            defense += d;
            toughness += t;
        }
    }
    (defense, toughness)
}

/// Vanilla armor mitigation formula (`minecraft.wiki/Armor`).
pub fn damage_after_armor(damage: f32, defense: f32, toughness: f32) -> f32 {
    if damage <= 0.0 || defense <= 0.0 {
        return damage.max(0.0);
    }
    let f = 2.0 + toughness / 4.0;
    let effective = (defense - damage / f).max(defense * 0.2).clamp(0.0, 20.0);
    damage * (1.0 - effective / 25.0)
}

/// Whether the player is actively blocking with a shield (holding a shield in
/// main hand or off-hand while sneaking).
pub fn is_shield_blocking(inventory: &PlayerInventory, sneaking: bool) -> bool {
    if !sneaking {
        return false;
    }
    inventory.held_item().map(ItemStack::item) == Some("minecraft:shield")
        || inventory.get_slot(OFF_HAND_SLOT).map(ItemStack::item) == Some("minecraft:shield")
}

/// Encodes clientbound `Set Entity Motion` (packet `103`): `eid: VarInt` + `LpVec3`.
pub fn entity_motion_packet(entity_id: i32, velocity: [f64; 3]) -> Packet {
    let mut body = Vec::with_capacity(12);
    put_varint(entity_id as u32, &mut body);
    put_velocity(velocity, &mut body);
    Packet {
        id: clientbound::SET_ENTITY_MOTION,
        body,
    }
}

impl Game {
    /// Sends the current world difficulty to one player.
    pub(super) fn send_difficulty(&self, id: ConnectionId) {
        if let Some(player) = self.players.get(&id) {
            player
                .handle
                .send(Outgoing::Packet(self.difficulty.packet()));
        }
    }

    /// Changes world difficulty, notifies all players, and despawns hostiles on Peaceful.
    pub(super) fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.difficulty = difficulty;
        self.broadcast(difficulty.packet());
        if difficulty == Difficulty::Peaceful {
            self.despawn_all_monsters();
        }
    }

    /// Applies entity-sourced combat damage to a player (hurt immunity, shield
    /// block, armor reduction, hurt/damage packets, knockback, and death).
    pub(super) fn damage_player_from_entity(
        &mut self,
        target_id: ConnectionId,
        raw_damage: f32,
        attacker_eid: i32,
        source_pos: [f64; 3],
        knockback: Option<[f64; 3]>,
        cause: Cause,
    ) -> bool {
        let Some(player) = self.players.get(&target_id) else {
            return false;
        };
        if player.health.dead
            || !takes_damage(player.game_mode)
            || player.hurt_ticks > 0
            || raw_damage <= 0.0
        {
            return false;
        }
        let target_eid = player.entity_id;
        let target_pos = player.position;
        if is_shield_blocking(&player.inventory, player.sneaking) {
            self.play_combat_sound(target_pos, "minecraft:item.shield.block", 1.0, 1.0);
            if let Some(p) = self.players.get_mut(&target_id) {
                p.hurt_ticks = PLAYER_HURT_IMMUNITY_TICKS;
            }
            return false;
        }
        let (defense, toughness) = worn_armor_stats(&player.inventory);
        let final_damage = damage_after_armor(raw_damage, defense, toughness);
        if let Some(p) = self.players.get_mut(&target_id) {
            p.hurt_ticks = PLAYER_HURT_IMMUNITY_TICKS;
        }

        let dx = target_pos[0] - source_pos[0];
        let dz = target_pos[2] - source_pos[2];
        let hurt_yaw = (-dx).atan2(dz).to_degrees() as f32;
        self.broadcast_player_damage(target_id, target_eid, attacker_eid, hurt_yaw);

        let vel = knockback.unwrap_or_else(|| {
            let len = (dx * dx + dz * dz).sqrt().max(0.001);
            [
                dx / len * PVP_KNOCKBACK_HORIZ,
                PVP_KNOCKBACK_VERT,
                dz / len * PVP_KNOCKBACK_HORIZ,
            ]
        });
        if let Some(p) = self.players.get(&target_id) {
            p.handle
                .send(Outgoing::Packet(entity_motion_packet(target_eid, vel)));
        }
        self.damage(target_id, final_damage, cause);
        true
    }

    /// Handles PvP melee attack when a player strikes another player entity.
    pub(super) fn try_attack_player(&mut self, attacker_id: ConnectionId, target_eid: i32) -> bool {
        let Some(target_id) = self
            .players
            .iter()
            .find_map(|(id, p)| (p.entity_id == target_eid && *id != attacker_id).then_some(*id))
        else {
            return false;
        };
        let Some(attacker) = self.players.get(&attacker_id) else {
            return true;
        };
        let attacker_eid = attacker.entity_id;
        let attacker_name = attacker.profile.name.clone();
        let attacker_pos = attacker.position;
        let eye = [
            attacker_pos[0],
            attacker_pos[1]
                + if attacker.sneaking {
                    SNEAK_EYE_HEIGHT
                } else {
                    EYE_HEIGHT
                },
            attacker_pos[2],
        ];
        let damage = weapon_damage(attacker.inventory.held_item().map(ItemStack::item));
        let Some(target) = self.players.get(&target_id) else {
            return true;
        };
        let cx = eye[0].clamp(target.position[0] - 0.3, target.position[0] + 0.3);
        let cy = eye[1].clamp(target.position[1], target.position[1] + 1.8);
        let cz = eye[2].clamp(target.position[2] - 0.3, target.position[2] + 0.3);
        let d2 = (eye[0] - cx).powi(2) + (eye[1] - cy).powi(2) + (eye[2] - cz).powi(2);
        if d2 > ATTACK_REACH * ATTACK_REACH {
            return true;
        }
        let _ = self.damage_player_from_entity(
            target_id,
            damage,
            attacker_eid,
            attacker_pos,
            None,
            Cause::Player(attacker_name),
        );
        true
    }

    fn broadcast_player_damage(
        &self,
        target_id: ConnectionId,
        target_eid: i32,
        attacker_eid: i32,
        hurt_yaw: f32,
    ) {
        let mut dmg_body = Vec::new();
        put_varint(target_eid as u32, &mut dmg_body);
        put_varint(0, &mut dmg_body);
        put_varint((attacker_eid + 1) as u32, &mut dmg_body);
        put_varint((attacker_eid + 1) as u32, &mut dmg_body);
        dmg_body.push(0);
        let dmg = Arc::new(Packet {
            id: clientbound::DAMAGE_EVENT,
            body: dmg_body,
        });

        let mut hurt_body = Vec::new();
        put_varint(target_eid as u32, &mut hurt_body);
        hurt_body.extend(hurt_yaw.to_be_bytes());
        let hurt = Arc::new(Packet {
            id: clientbound::HURT_ANIMATION,
            body: hurt_body,
        });

        for (vid, viewer) in &self.players {
            if *vid == target_id || viewer.seen.contains(&target_eid) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&dmg)));
                viewer.handle.send(Outgoing::Shared(Arc::clone(&hurt)));
            }
        }
    }

    pub(super) fn play_combat_sound(
        &mut self,
        pos: [f64; 3],
        sound: &str,
        volume: f32,
        pitch: f32,
    ) {
        let Some(sound_id) = self.ids.sound_event_id(sound) else {
            return;
        };
        let seed = self.random.next_long();
        let mut body = Vec::new();
        put_varint(sound_id + 1, &mut body);
        put_varint(7, &mut body); // PLAYERS
        body.extend(((pos[0] * 8.0) as i32).to_be_bytes());
        body.extend(((pos[1] * 8.0) as i32).to_be_bytes());
        body.extend(((pos[2] * 8.0) as i32).to_be_bytes());
        body.extend(volume.to_be_bytes());
        body.extend(pitch.to_be_bytes());
        body.extend(seed.to_be_bytes());
        let pkt = Arc::new(Packet {
            id: clientbound::SOUND,
            body,
        });
        for viewer in self.players.values() {
            let d2 = (viewer.position[0] - pos[0]).powi(2)
                + (viewer.position[1] - pos[1]).powi(2)
                + (viewer.position[2] - pos[2]).powi(2);
            if d2 <= 256.0 {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&pkt)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_armor_mitigation_and_difficulty_packet_match_26_3() {
        // Full diamond armor = 20 defense, 8 toughness.
        // Against 10 damage: effective = max(4, 20 - 10/4) = 17.5 -> 10 * (1 - 17.5/25) = 3.0.
        let mitigated = damage_after_armor(10.0, 20.0, 8.0);
        assert!((mitigated - 3.0).abs() < 1e-4, "got {mitigated}");

        // Full iron armor = 15 defense, 0 toughness.
        // Against 4 damage: effective = max(3, 15 - 4/2) = 13 -> 4 * (1 - 13/25) = 1.92.
        let iron = damage_after_armor(4.0, 15.0, 0.0);
        assert!((iron - 1.92).abs() < 1e-4, "got {iron}");

        // Verified live on Official 26.3: Normal difficulty packet is `02 00`.
        assert_eq!(Difficulty::Normal.packet().body, vec![0x02, 0x00]);
        assert_eq!(Difficulty::Peaceful.packet().body, vec![0x00, 0x00]);
    }
}
