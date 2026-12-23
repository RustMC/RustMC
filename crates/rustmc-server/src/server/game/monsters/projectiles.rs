//! Arrow projectiles (`minecraft:arrow`) fired by skeletons.
//!
//! Why: skeletons attack from range rather than melee; arrows need gravity,
//! air drag, player hitbox collision, solid-block impact, and viewer sync.
//! Done: spawning `minecraft:arrow` with the velocity of a shot,
//! gravity (`0.05`) + drag (`0.99`), player AABB hit detection with armor/shield
//! damage and `entity.arrow.hit_player` sound, solid-block hit stop +
//! `entity.arrow.hit` sound, and despawn after 60s.
//! TODO: player bow charging/shooting, pickup of landed player arrows, and
//! piercing/flame enchantments.
//!
//! Sources: `minecraft:arrow` entity type ID (`6`) and `entity.arrow.*` sound
//! IDs from Official Java 26.3 `reports/registries.json`; minecraft.wiki `Arrow`.

use std::sync::Arc;

use super::super::health::is_in_void;
use super::packets::remove_entity;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::protocol::entity_spawn::{EntitySpawnFields, SpawnEntityPacket, angle_to_byte};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::game::Game;
use crate::server::game::explosion::blast::damage_to_player;
use crate::server::game::health::Cause;
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of;

pub const ARROW_ENTITY_TYPE: &str = "minecraft:arrow";
const ARROW_GRAVITY: f64 = 0.05;
const ARROW_DRAG: f64 = 0.99;
const ARROW_MAX_AGE_TICKS: u32 = 1_200;
const PATH_LINEAR: u32 = 0;

/// One live arrow entity in flight or stuck in a block.
#[derive(Debug, Clone)]
pub(in crate::server::game) struct Arrow {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub shooter_eid: i32,
    pub shooter_name: &'static str,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// Damage for each block per tick of its speed.
    pub damage: f64,
    pub in_ground: bool,
    pub age: u32,
    pub moved: bool,
}

impl Arrow {
    /// What it takes from a player on Normal: more the faster it is, in whole
    /// points.
    fn hit_damage(&self) -> f32 {
        let speed = self.velocity.iter().map(|v| v * v).sum::<f64>().sqrt();
        (speed * self.damage).ceil() as f32
    }
}

/// An arrow as it leaves the bow.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shot {
    /// The entity that shoots.
    pub shooter: i32,
    pub from: [f64; 3],
    pub velocity: [f64; 3],
    pub damage: f64,
}

/// Yaw and pitch of something that flies along `velocity`.
fn flight_angles(velocity: [f64; 3]) -> (f32, f32) {
    let [x, y, z] = velocity;
    let yaw = x.atan2(z).to_degrees() as f32;
    let pitch = y.atan2(x.hypot(z).max(0.01)).to_degrees() as f32;
    (yaw, pitch)
}

fn arrow_spawn_packet(arrow: &Arrow, entity_type: i32) -> Option<Packet> {
    let yaw = angle_to_byte(f64::from(arrow.yaw));
    let pitch = angle_to_byte(f64::from(arrow.pitch));
    let spawn = SpawnEntityPacket::new(EntitySpawnFields {
        entity_id: arrow.entity_id,
        uuid: arrow.uuid,
        entity_type,
        position: arrow.position,
        pitch,
        yaw,
        head_yaw: yaw,
        data: arrow.shooter_eid,
    })
    .ok()?
    .with_velocity(arrow.velocity);
    let mut body = Vec::new();
    spawn.encode_payload(&mut body);
    Some(Packet {
        id: clientbound::ADD_ENTITY,
        body,
    })
}

fn arrow_position_packet(arrow: &Arrow) -> Packet {
    let mut body = Vec::with_capacity(40);
    put_varint(arrow.entity_id as u32, &mut body);
    put_varint(PATH_LINEAR, &mut body);
    for c in arrow.position {
        body.extend(c.to_be_bytes());
    }
    body.extend(arrow.yaw.to_be_bytes());
    body.extend(arrow.pitch.to_be_bytes());
    body.push(u8::from(arrow.in_ground));
    Packet {
        id: clientbound::ENTITY_POSITION_SYNC,
        body,
    }
}

impl Game {
    /// Lets an arrow fly.
    pub(super) fn spawn_arrow(&mut self, shooter_name: &'static str, shot: Shot) {
        if self.monster_types.arrow.is_none() {
            return;
        }
        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let mut uuid = [0u8; 16];
        if random_bytes(&mut uuid).is_err() {
            return;
        }
        let (yaw, pitch) = flight_angles(shot.velocity);
        self.arrows.insert(
            entity_id,
            Arrow {
                entity_id,
                uuid,
                shooter_eid: shot.shooter,
                shooter_name,
                position: shot.from,
                velocity: shot.velocity,
                yaw,
                pitch,
                damage: shot.damage,
                in_ground: false,
                age: 0,
                moved: true,
            },
        );
        self.play_monster_sound(shot.from, "minecraft:entity.skeleton.shoot", 1.0, 1.0);
    }

    /// Ticks all active arrows: trajectory, player/block collisions, and viewer sync.
    pub(super) fn tick_arrows(&mut self) {
        let Some(entity_type) = self.monster_types.arrow.and_then(|t| i32::try_from(t).ok()) else {
            return;
        };
        if self.arrows.is_empty() {
            return;
        }

        let players: Vec<(ConnectionId, [f64; 3])> = self
            .players
            .iter()
            .filter(|(_, p)| !p.health.dead && p.game_mode != GameMode::Spectator)
            .map(|(id, p)| (*id, p.position))
            .collect();

        let ids: Vec<i32> = self.arrows.keys().copied().collect();
        let mut to_remove = Vec::new();
        let mut player_hits: Vec<(ConnectionId, f32, i32, &'static str, [f64; 3])> = Vec::new();
        let mut block_hits: Vec<[f64; 3]> = Vec::new();

        for eid in ids {
            let Some(mut arrow) = self.arrows.remove(&eid) else {
                continue;
            };
            arrow.age = arrow.age.saturating_add(1);
            if arrow.age >= ARROW_MAX_AGE_TICKS || is_in_void(arrow.position[1]) {
                to_remove.push(eid);
                continue;
            }
            // It is first shown where it left the bow.
            if !arrow.in_ground && arrow.age > 1 {
                let next = [
                    arrow.position[0] + arrow.velocity[0],
                    arrow.position[1] + arrow.velocity[1],
                    arrow.position[2] + arrow.velocity[2],
                ];
                // Check player hit along segment (midpoint + endpoint for fast arrows).
                let mut hit_player = None;
                for sample in [
                    [
                        (arrow.position[0] + next[0]) * 0.5,
                        (arrow.position[1] + next[1]) * 0.5,
                        (arrow.position[2] + next[2]) * 0.5,
                    ],
                    next,
                ] {
                    for &(pid, ppos) in &players {
                        if (sample[0] - ppos[0]).abs() <= 0.5
                            && sample[1] >= ppos[1]
                            && sample[1] <= ppos[1] + 1.9
                            && (sample[2] - ppos[2]).abs() <= 0.5
                        {
                            hit_player = Some(pid);
                            break;
                        }
                    }
                    if hit_player.is_some() {
                        break;
                    }
                }
                if let Some(pid) = hit_player {
                    player_hits.push((
                        pid,
                        arrow.hit_damage(),
                        arrow.shooter_eid,
                        arrow.shooter_name,
                        arrow.position,
                    ));
                    to_remove.push(eid);
                    continue;
                }

                // Check solid block impact.
                let bx = next[0].floor() as i32;
                let by = next[1].floor() as i32;
                let bz = next[2].floor() as i32;
                if self.is_monster_solid(bx, by, bz) {
                    arrow.position = next;
                    arrow.velocity = [0.0; 3];
                    arrow.in_ground = true;
                    arrow.moved = true;
                    block_hits.push(next);
                } else {
                    arrow.position = next;
                    arrow.velocity[0] *= ARROW_DRAG;
                    arrow.velocity[1] = arrow.velocity[1] * ARROW_DRAG - ARROW_GRAVITY;
                    arrow.velocity[2] *= ARROW_DRAG;
                    (arrow.yaw, arrow.pitch) = flight_angles(arrow.velocity);
                    arrow.moved = true;
                }
            }
            self.arrows.insert(eid, arrow);
        }

        for (pid, dmg, shooter_eid, shooter_name, pos) in player_hits {
            let dmg = damage_to_player(dmg, self.difficulty);
            if self.damage_player_from_entity(
                pid,
                dmg,
                shooter_eid,
                pos,
                None,
                Cause::Arrow(shooter_name),
            ) {
                self.play_monster_sound(pos, "minecraft:entity.arrow.hit_player", 0.5, 1.0);
            }
        }
        for pos in block_hits {
            self.play_monster_sound(pos, "minecraft:entity.arrow.hit", 1.0, 1.2);
        }
        for eid in to_remove {
            let pkt = Arc::new(remove_entity(eid));
            for viewer in self.players.values_mut() {
                if viewer.seen.remove(&eid) {
                    viewer.handle.send(Outgoing::Shared(Arc::clone(&pkt)));
                }
            }
        }

        for arrow in self.arrows.values_mut() {
            let chunk = chunk_of(arrow.position[0], arrow.position[2]);
            let spawn = arrow_spawn_packet(arrow, entity_type);
            let moved = arrow.moved.then(|| Arc::new(arrow_position_packet(arrow)));
            arrow.moved = false;
            for viewer in self.players.values_mut() {
                let visible = viewer.view.has_sent(chunk);
                let known = viewer.seen.contains(&arrow.entity_id);
                if visible && !known {
                    if let Some(pkt) = &spawn {
                        viewer.handle.send(Outgoing::Packet(pkt.clone()));
                    }
                    viewer.seen.insert(arrow.entity_id);
                } else if !visible && known {
                    viewer.seen.remove(&arrow.entity_id);
                    viewer
                        .handle
                        .send(Outgoing::Packet(remove_entity(arrow.entity_id)));
                } else if visible && let Some(pkt) = &moved {
                    viewer.handle.send(Outgoing::Shared(Arc::clone(pkt)));
                }
            }
        }
    }
}
