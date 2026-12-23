//! Experience orbs (`minecraft:experience_orb`) and player experience leveling.
//!
//! Why: breeding animals, killing mobs, and dying all produce XP orbs that
//! float toward nearby players, fill the XP bar, increment player level, and
//! persist in `player.dat`.
//! Done: vanilla `xp_needed_for_level` formula; `PlayerXp` progression, death
//! drop calculation, and `Set Experience` (packet 105) encoding; `XpOrb`
//! spawning with vanilla chunk splitting, gravity, player attraction within 8
//! blocks, pickup within 1.5 blocks with pickup/level-up sounds, 5-minute
//! despawn, and chunk-scoped viewer tracking.
//! TODO: merging nearby orbs of the same value, `/xp` / `/experience` commands,
//! enchanting/anvil XP spending, and ore-mining XP drops.
//!
//! Sources: `minecraft:experience_orb` entity type ID (`50`), `Set Entity Data`
//! index `8` (VarInt value, `08 01 <val> ff`), `Set Experience` (packet `105`,
//! verified `5` XP -> `3f36db6e0005`), and `entity.experience_orb.pickup` /
//! `entity.player.levelup` sound IDs measured live on Official Java 26.3
//! (`docs/PROVENANCE.md`); minecraft.wiki `Experience`.

use std::sync::Arc;

use super::Game;
use super::health::is_in_void;
use crate::chunk_adapter::StateKind;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::protocol::entity_spawn::{
    EntitySpawnFields, METADATA_TERMINATOR, RemoveEntitiesPacket, SpawnEntityPacket,
};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of;
use crate::storage::players::PlayerData;

/// Registry name of the experience orb entity type.
pub const XP_ORB_ENTITY_TYPE: &str = "minecraft:experience_orb";

/// Entity metadata index & serializer for `ExperienceOrb.DATA_VALUE` (verified live on 26.3).
const META_ORB_VALUE: u8 = 8;
const META_TYPE_VARINT: u32 = 1;
/// Entity Position Sync path type (0 = Linear).
const PATH_LINEAR: u32 = 0;

/// Width and height of an orb.
pub const ORB_SIZE: f64 = 0.5;
/// Height of an orb's eyes, where explosions push it.
pub const ORB_EYE_HEIGHT: f64 = 0.425;
/// Health of an orb that appears.
const ORB_HEALTH: f32 = 5.0;
/// Orb despawn age in ticks (5 minutes).
const ORB_MAX_AGE_TICKS: u32 = 6_000;
/// Range within which an orb accelerates toward a player.
const ORB_ATTRACT_RANGE: f64 = 8.0;
/// Range within which a player collects an orb.
const ORB_PICKUP_RANGE: f64 = 1.5;
/// Gravity applied to falling XP orbs per tick.
const ORB_GRAVITY: f64 = 0.03;
/// Air drag factor per tick.
const ORB_DRAG: f64 = 0.98;
/// Vanilla `SoundSource.PLAYERS` ordinal (7).
const SOUND_SOURCE_PLAYERS: u32 = 7;
const SOUND_COORD_SCALE: i32 = 8;
const SOUND_BASE_RANGE: f64 = 16.0;

/// Vanilla XP orb value split thresholds (descending).
const ORB_SPLITS: &[u32] = &[2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];

/// Experience points needed to advance from `level` to `level + 1` (vanilla formula).
pub fn xp_needed_for_level(level: u32) -> u32 {
    if level >= 31 {
        9 * level - 158
    } else if level >= 16 {
        5 * level - 38
    } else {
        2 * level + 7
    }
}

/// Splits a total XP amount into vanilla-sized orb values.
pub fn split_xp_values(mut total: u32) -> Vec<u32> {
    let mut out = Vec::new();
    while total > 0 {
        let chunk = ORB_SPLITS
            .iter()
            .copied()
            .find(|&v| total >= v)
            .unwrap_or(1);
        out.push(chunk);
        total -= chunk;
    }
    out
}

/// Per-player experience state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerXp {
    pub level: u32,
    pub progress: f32,
    pub total: u32,
}

impl PlayerXp {
    pub fn from_data(data: &PlayerData) -> Self {
        Self {
            level: data.xp_level,
            progress: data.xp_progress.clamp(0.0, 0.99999),
            total: data.xp_total,
        }
    }

    /// Adds `points` experience, advancing levels as needed. Returns `true`
    /// when the player reached a multiple-of-5 level (triggers level-up chime).
    pub fn add(&mut self, points: u32) -> bool {
        if points == 0 {
            return false;
        }
        self.total = self.total.saturating_add(points);
        let mut rem = self.progress * xp_needed_for_level(self.level) as f32 + points as f32;
        let mut chime = false;
        loop {
            let need = xp_needed_for_level(self.level) as f32;
            if rem < need {
                self.progress = (rem / need).clamp(0.0, 0.99999);
                break;
            }
            rem -= need;
            self.level = self.level.saturating_add(1);
            if self.level.is_multiple_of(5) {
                chime = true;
            }
        }
        chime
    }

    /// Vanilla XP dropped when a player dies (`min(level * 7, 100)`).
    pub fn death_drop_xp(&self) -> u32 {
        self.level.saturating_mul(7).min(100)
    }

    pub fn reset(&mut self) {
        self.level = 0;
        self.progress = 0.0;
        self.total = 0;
    }

    /// Encodes clientbound `Set Experience` (packet `105`):
    /// `progress: f32`, `level: VarInt`, `total: VarInt`.
    pub fn packet(&self) -> Packet {
        let mut body = Vec::with_capacity(14);
        body.extend(self.progress.to_be_bytes());
        put_varint(self.level, &mut body);
        put_varint(self.total, &mut body);
        Packet {
            id: clientbound::SET_EXPERIENCE,
            body,
        }
    }
}

/// One live experience orb entity in the world.
#[derive(Debug, Clone)]
pub(super) struct XpOrb {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub value: u32,
    pub age: u32,
    pub health: f32,
    pub moved: bool,
}

fn orb_metadata_packet(entity_id: i32, value: u32) -> Packet {
    let mut body = Vec::with_capacity(10);
    put_varint(entity_id as u32, &mut body);
    body.push(META_ORB_VALUE);
    put_varint(META_TYPE_VARINT, &mut body);
    put_varint(value, &mut body);
    body.push(METADATA_TERMINATOR);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

fn orb_spawn_packets(orb: &XpOrb, entity_type: i32) -> Option<[Packet; 2]> {
    let spawn = SpawnEntityPacket::new(EntitySpawnFields {
        entity_id: orb.entity_id,
        uuid: orb.uuid,
        entity_type,
        position: orb.position,
        pitch: 0,
        yaw: 0,
        head_yaw: 0,
        data: 0,
    })
    .ok()?
    .with_velocity(orb.velocity);
    let mut body = Vec::new();
    spawn.encode_payload(&mut body);
    Some([
        Packet {
            id: clientbound::ADD_ENTITY,
            body,
        },
        orb_metadata_packet(orb.entity_id, orb.value),
    ])
}

fn orb_position_packet(orb: &XpOrb) -> Packet {
    let mut body = Vec::with_capacity(40);
    put_varint(orb.entity_id as u32, &mut body);
    put_varint(PATH_LINEAR, &mut body);
    for coord in orb.position {
        body.extend(coord.to_be_bytes());
    }
    body.extend(0.0f32.to_be_bytes());
    body.extend(0.0f32.to_be_bytes());
    body.push(0);
    Packet {
        id: clientbound::ENTITY_POSITION_SYNC,
        body,
    }
}

fn remove_orb_packet(entity_id: i32) -> Packet {
    let mut body = Vec::new();
    RemoveEntitiesPacket::single(entity_id).encode_payload(&mut body);
    Packet {
        id: clientbound::REMOVE_ENTITIES,
        body,
    }
}

impl Game {
    /// Sends a player their current experience level and progress bar.
    pub(super) fn send_experience(&self, id: ConnectionId) {
        if let Some(player) = self.players.get(&id) {
            player.handle.send(Outgoing::Packet(player.xp.packet()));
        }
    }

    /// Spawns one or more experience orbs totaling `total_xp` at `pos`.
    pub(super) fn spawn_xp_orbs(&mut self, pos: [f64; 3], total_xp: u32) {
        if total_xp == 0 || self.xp_orb_entity_type.is_none() {
            return;
        }
        for value in split_xp_values(total_xp) {
            let entity_id = self.next_entity_id;
            self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
            let mut uuid = [0u8; 16];
            if random_bytes(&mut uuid).is_err() {
                return;
            }
            let vx = (self.random.next_double() * 0.2 - 0.1) * 2.0;
            let vy = 0.2 + self.random.next_double() * 0.15;
            let vz = (self.random.next_double() * 0.2 - 0.1) * 2.0;
            self.xp_orbs.insert(
                entity_id,
                XpOrb {
                    entity_id,
                    uuid,
                    position: pos,
                    velocity: [vx, vy, vz],
                    value,
                    age: 0,
                    health: ORB_HEALTH,
                    moved: true,
                },
            );
        }
    }

    /// Hurts and pushes an orb in an explosion, which may destroy it.
    pub(super) fn blast_orb(&mut self, entity_id: i32, damage: f32, push: [f64; 3]) {
        let Some(orb) = self.xp_orbs.get_mut(&entity_id) else {
            return;
        };
        // What is left of a point is lost.
        orb.health = (orb.health - damage).trunc();
        for (speed, push) in orb.velocity.iter_mut().zip(push) {
            *speed += push;
        }
        orb.moved = true;
        if orb.health <= 0.0 {
            self.remove_orb(entity_id);
        }
    }

    /// Ticks XP orb gravity, player attraction, pickup, despawn, and viewer sync.
    pub(super) fn tick_xp_orbs(&mut self) {
        let Some(entity_type) = self.xp_orb_entity_type.and_then(|t| i32::try_from(t).ok()) else {
            return;
        };
        if self.xp_orbs.is_empty() {
            return;
        }

        let targets: Vec<(ConnectionId, [f64; 3])> = self
            .players
            .iter()
            .filter(|(_, p)| !p.health.dead && p.game_mode != GameMode::Spectator)
            .map(|(id, p)| (*id, [p.position[0], p.position[1] + 0.9, p.position[2]]))
            .collect();

        let ids: Vec<i32> = self.xp_orbs.keys().copied().collect();
        let mut to_remove = Vec::new();
        let mut pickups: Vec<(ConnectionId, u32, [f64; 3])> = Vec::new();

        for eid in ids {
            let Some(mut orb) = self.xp_orbs.remove(&eid) else {
                continue;
            };
            orb.age = orb.age.saturating_add(1);
            if orb.age >= ORB_MAX_AGE_TICKS || is_in_void(orb.position[1]) {
                to_remove.push(eid);
                continue;
            }

            // Find nearest living player within attraction/pickup range.
            let mut nearest: Option<(ConnectionId, [f64; 3], f64)> = None;
            for &(pid, ppos) in &targets {
                let d2 = (ppos[0] - orb.position[0]).powi(2)
                    + (ppos[1] - orb.position[1]).powi(2)
                    + (ppos[2] - orb.position[2]).powi(2);
                if d2 <= ORB_ATTRACT_RANGE * ORB_ATTRACT_RANGE
                    && nearest.is_none_or(|(_, _, best)| d2 < best)
                {
                    nearest = Some((pid, ppos, d2));
                }
            }

            if let Some((pid, ppos, d2)) = nearest {
                if d2 <= ORB_PICKUP_RANGE * ORB_PICKUP_RANGE {
                    pickups.push((pid, orb.value, orb.position));
                    to_remove.push(eid);
                    continue;
                }
                let dist = d2.sqrt().max(0.01);
                let strength = (1.0 - dist / ORB_ATTRACT_RANGE).powi(2) * 0.12;
                orb.velocity[0] += (ppos[0] - orb.position[0]) / dist * strength;
                orb.velocity[1] += (ppos[1] - orb.position[1]) / dist * strength;
                orb.velocity[2] += (ppos[2] - orb.position[2]) / dist * strength;
            } else {
                orb.velocity[1] = (orb.velocity[1] - ORB_GRAVITY).max(-0.5);
            }

            let prev = orb.position;
            orb.position[0] += orb.velocity[0];
            orb.position[1] += orb.velocity[1];
            orb.position[2] += orb.velocity[2];

            let bx = orb.position[0].floor() as i32;
            let by = (orb.position[1] - 0.05).floor() as i32;
            let bz = orb.position[2].floor() as i32;
            let on_solid = self
                .store
                .block(bx, by, bz)
                .and_then(|s| self.source.tables.kind(s))
                .is_some_and(|k| !matches!(k, StateKind::Air | StateKind::Fluid));
            if on_solid && orb.velocity[1] < 0.0 {
                orb.position[1] = f64::from(by + 1);
                orb.velocity[1] = 0.0;
                orb.velocity[0] *= 0.8;
                orb.velocity[2] *= 0.8;
            } else {
                orb.velocity[0] *= ORB_DRAG;
                orb.velocity[1] *= ORB_DRAG;
                orb.velocity[2] *= ORB_DRAG;
            }

            let moved_sq = (orb.position[0] - prev[0]).powi(2)
                + (orb.position[1] - prev[1]).powi(2)
                + (orb.position[2] - prev[2]).powi(2);
            if moved_sq > 1e-6 {
                orb.moved = true;
            }
            self.xp_orbs.insert(eid, orb);
        }

        for (pid, value, pos) in pickups {
            let chime = if let Some(player) = self.players.get_mut(&pid) {
                let chime = player.xp.add(value);
                player.handle.send(Outgoing::Packet(player.xp.packet()));
                chime
            } else {
                false
            };
            let pitch = 0.55 + (self.random.next_double() as f32) * 0.7;
            self.play_xp_sound(pos, "minecraft:entity.experience_orb.pickup", 0.1, pitch);
            if chime {
                self.play_xp_sound(pos, "minecraft:entity.player.levelup", 0.75, 1.0);
            }
        }

        for eid in to_remove {
            self.remove_orb(eid);
        }

        for orb in self.xp_orbs.values_mut() {
            let chunk = chunk_of(orb.position[0], orb.position[2]);
            let spawn = orb_spawn_packets(orb, entity_type);
            let moved = orb.moved.then(|| Arc::new(orb_position_packet(orb)));
            orb.moved = false;
            for viewer in self.players.values_mut() {
                let visible = viewer.view.has_sent(chunk);
                let known = viewer.seen.contains(&orb.entity_id);
                if visible && !known {
                    if let Some([add, data]) = &spawn {
                        viewer.handle.send(Outgoing::Packet(add.clone()));
                        viewer.handle.send(Outgoing::Packet(data.clone()));
                    }
                    viewer.seen.insert(orb.entity_id);
                } else if !visible && known {
                    viewer.seen.remove(&orb.entity_id);
                    viewer
                        .handle
                        .send(Outgoing::Packet(remove_orb_packet(orb.entity_id)));
                } else if visible && let Some(pkt) = &moved {
                    viewer.handle.send(Outgoing::Shared(Arc::clone(pkt)));
                }
            }
        }
    }

    /// Takes an orb out of the world and the view of players.
    fn remove_orb(&mut self, entity_id: i32) {
        self.xp_orbs.remove(&entity_id);
        let packet = Arc::new(remove_orb_packet(entity_id));
        for viewer in self.players.values_mut() {
            if viewer.seen.remove(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    fn play_xp_sound(&mut self, pos: [f64; 3], sound: &str, volume: f32, pitch: f32) {
        let Some(sound_id) = self.ids.sound_event_id(sound) else {
            return;
        };
        let seed = self.random.next_long();
        let mut body = Vec::new();
        put_varint(sound_id + 1, &mut body);
        put_varint(SOUND_SOURCE_PLAYERS, &mut body);
        body.extend(((pos[0] * f64::from(SOUND_COORD_SCALE)) as i32).to_be_bytes());
        body.extend(((pos[1] * f64::from(SOUND_COORD_SCALE)) as i32).to_be_bytes());
        body.extend(((pos[2] * f64::from(SOUND_COORD_SCALE)) as i32).to_be_bytes());
        body.extend(volume.to_be_bytes());
        body.extend(pitch.to_be_bytes());
        body.extend(seed.to_be_bytes());
        let pkt = Arc::new(Packet {
            id: clientbound::SOUND,
            body,
        });
        let max_sq = SOUND_BASE_RANGE * SOUND_BASE_RANGE;
        for viewer in self.players.values() {
            let dx = viewer.position[0] - pos[0];
            let dy = viewer.position[1] - pos[1];
            let dz = viewer.position[2] - pos[2];
            if dx * dx + dy * dy + dz * dz <= max_sq {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&pkt)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_level_thresholds_and_set_experience_match_official_26_3() {
        assert_eq!(xp_needed_for_level(0), 7);
        assert_eq!(xp_needed_for_level(15), 37);
        assert_eq!(xp_needed_for_level(16), 42);
        assert_eq!(xp_needed_for_level(30), 112);
        assert_eq!(xp_needed_for_level(31), 121);

        // Verified live on Official 26.3: 5 XP -> progress = 5/7 (3f36db6e), level = 0, total = 5.
        let mut xp = PlayerXp::default();
        assert!(!xp.add(5));
        assert_eq!(xp.level, 0);
        assert_eq!(xp.total, 5);
        assert_eq!(xp.packet().body, vec![0x3f, 0x36, 0xdb, 0x6e, 0x00, 0x05]);

        // 2 more XP reaches level 1; reaching level 5 triggers levelup chime.
        assert!(!xp.add(2));
        assert_eq!(xp.level, 1);
        assert!(xp.add(48)); // total 55 XP = level 5 exact (7+9+11+13+15=55)
        assert_eq!(xp.level, 5);
        assert_eq!(xp.death_drop_xp(), 35);
    }

    #[test]
    fn orb_metadata_and_value_splitting_match_official_26_3() {
        // Verified live on Official 26.3: index 8, serializer 1 (VarInt), value 5 -> `08 01 05 ff`.
        let meta = orb_metadata_packet(1, 5);
        assert_eq!(&meta.body[1..], &[0x08, 0x01, 0x05, 0xff]);
        assert_eq!(split_xp_values(10), vec![7, 3]);
        assert_eq!(split_xp_values(5), vec![3, 1, 1]);
    }
}
