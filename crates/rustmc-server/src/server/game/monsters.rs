//! Hostile monsters: zombie (`minecraft:zombie`), skeleton (`minecraft:skeleton`),
//! spider (`minecraft:spider`), and creeper (`minecraft:creeper`) with
//! chasing AI, melee & ranged bow attacks, spider wall climbing & daylight
//! neutrality, undead sunlight burning, creeper fuse & block-breaking explosions,
//! natural night spawning, Peaceful despawning, and vanilla loot + XP drops.
//!
//! Why: Survival gameplay needs genuine nighttime danger and combat loops with
//! distinct mob behaviors, armor/shield counterplay, and loot rewards.
//! Done: `MonsterKind`, `MonsterTypeIds`, `Monster`; zombie melee chase +
//! sunlight burn; skeleton bow equipment + arrow shooting + strafing/retreat +
//! sunlight burn; spider daylight neutrality + provocation + vertical wall
//! climbing; creeper silent approach + 30-tick swell/cancel fuse + `EXPLODE`
//! (`36`) packet with block destruction, distance-scaled damage, and player
//! knockback; natural night spawning (`24..48` blocks) & Peaceful despawning;
//! player melee attacks with knockback, hurt frames, death animation, vanilla
//! loot, and `5 XP` orb drops.
//! Not done: charged creepers (lightning), spider jockeys, baby zombies,
//! mob pathfinding around walls (uses direct steering + ledge jump / wall climb),
//! and cave block-light spawning during daytime.
//!
//! Sources: entity type IDs (`zombie=154`, `skeleton=118`, `spider=127`,
//! `creeper=32`, `arrow=6`), metadata indices (index `0` on-fire, index `9`
//! health, creeper index `16` swell), `Set Equipment` (`104`), `Explode` (`36`),
//! and `entity.*` sound IDs measured live on Official Java 26.3
//! (`docs/PROVENANCE.md`); minecraft.wiki `Zombie`, `Skeleton`, `Spider`, `Creeper`.

mod packets;
mod projectiles;
mod species;

use std::sync::Arc;

use packets::{
    ExplodeIds, explode_packet, monster_metadata_packet, monster_movement_packets,
    monster_spawn_packets, remove_entity,
};
pub(super) use projectiles::{ARROW_ENTITY_TYPE, Arrow};
pub use species::MonsterKind;
pub(super) use species::{Monster, MonsterTypeIds};

use super::Game;
use super::animals::{
    ATTACK_REACH, DEATH_REMOVE_TICKS, ENTITY_EVENT_DEATH, HURT_IMMUNITY_TICKS, box_clear,
    is_passable_block, weapon_damage,
};
use super::blocks::EYE_HEIGHT;
use super::combat::Difficulty;
use super::health::{Cause, takes_damage};
use crate::chunk_adapter::StateKind;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::column::MAX_Y;
use crate::server::world::view::chunk_of;

const SNEAK_EYE_HEIGHT: f64 = 1.27;
const GRAVITY: f64 = 0.08;
const JUMP_VELOCITY: f64 = 0.42;
const WATER_BUOYANCY: f64 = 0.05;
const BOX_EPS: f64 = 0.01;

const KNOCKBACK_HORIZONTAL: f64 = 0.38;
const KNOCKBACK_VERTICAL: f64 = 0.28;
const MELEE_COOLDOWN_TICKS: u32 = 20;
const CREEPER_FUSE_TICKS: u32 = 30;
const CREEPER_IGNITE_RANGE: f64 = 3.0;
const CREEPER_CANCEL_RANGE: f64 = 7.0;
const CREEPER_EXPLOSION_RADIUS: f32 = 3.0;
const HOSTILE_XP_REWARD: u32 = 5;

const NATURAL_HOSTILE_CAP: usize = 24;
const NATURAL_HOSTILE_INTERVAL: u64 = 100;
const SOUND_SOURCE_HOSTILE: u32 = 5;
const SOUND_BASE_RANGE: f64 = 16.0;
const SOUND_COORD_SCALE: i32 = 8;

/// Whether `day_time` falls in Overworld night (`13000..23000`).
pub fn is_night_time(day_time: u64) -> bool {
    let t = day_time % 24_000;
    (13_000..23_000).contains(&t)
}

impl Game {
    /// Spawns a hostile monster at `position`. Blocked on `Difficulty::Peaceful`.
    pub(super) fn spawn_monster(&mut self, kind: MonsterKind, position: [f64; 3]) -> Option<i32> {
        if self.difficulty == Difficulty::Peaceful {
            return None;
        }
        self.monster_types.get(kind)?;
        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let mut uuid = [0u8; 16];
        random_bytes(&mut uuid).ok()?;
        let yaw = (self.random.next_double() * 360.0 - 180.0) as f32;
        let idle_ticks = 20 + self.random.next_int() % 60;
        let ambient_ticks = 160 + self.random.next_int() % 180;
        self.monsters.insert(
            entity_id,
            Monster {
                kind,
                entity_id,
                uuid,
                position,
                velocity: [0.0; 3],
                yaw,
                pitch: 0.0,
                on_ground: false,
                health: kind.max_health(),
                hurt_ticks: 0,
                attack_cooldown: 10,
                dying_ticks: None,
                on_fire: false,
                fire_changed: false,
                fire_damage_ticks: 0,
                swelling: false,
                swell_changed: false,
                fuse_ticks: 0,
                provoked_ticks: 0,
                wander_target: None,
                idle_ticks,
                ambient_ticks,
                moved: true,
                meta_dirty: false,
            },
        );
        Some(entity_id)
    }

    /// Removes every hostile monster immediately (used when switching to Peaceful).
    pub(super) fn despawn_all_monsters(&mut self) {
        let ids: Vec<i32> = self.monsters.keys().copied().collect();
        self.monsters.clear();
        for eid in ids {
            self.remove_monster_for_viewers(eid);
        }
    }

    /// Handles player melee attack on a hostile monster. Returns `true` if
    /// `entity_id` belongs to a monster.
    pub(super) fn try_attack_monster(&mut self, id: ConnectionId, entity_id: i32) -> bool {
        if !self.monsters.contains_key(&entity_id) {
            return false;
        }
        let Some(player) = self.players.get(&id) else {
            return true;
        };
        if player.health.dead || player.game_mode == GameMode::Spectator {
            return true;
        }
        let attacker_eid = player.entity_id;
        let attacker_pos = player.position;
        let eye = [
            player.position[0],
            player.position[1]
                + if player.sneaking {
                    SNEAK_EYE_HEIGHT
                } else {
                    EYE_HEIGHT
                },
            player.position[2],
        ];
        let damage = weapon_damage(player.inventory.held_item().map(ItemStack::item));
        let Some(mob) = self.monsters.get_mut(&entity_id) else {
            return true;
        };
        if !mob.is_alive()
            || mob.hurt_ticks > 0
            || mob.distance_sq_to_eye(eye) > ATTACK_REACH * ATTACK_REACH
        {
            return true;
        }
        mob.health = (mob.health - damage).max(0.0);
        mob.hurt_ticks = HURT_IMMUNITY_TICKS;
        mob.provoked_ticks = 600;
        let dx = mob.position[0] - attacker_pos[0];
        let dz = mob.position[2] - attacker_pos[2];
        let len = (dx * dx + dz * dz).sqrt().max(0.001);
        mob.velocity[0] = dx / len * KNOCKBACK_HORIZONTAL;
        mob.velocity[1] = KNOCKBACK_VERTICAL;
        mob.velocity[2] = dz / len * KNOCKBACK_HORIZONTAL;
        mob.on_ground = false;
        mob.moved = true;
        mob.meta_dirty = true;

        let killed = mob.health <= 0.0;
        let pos = mob.position;
        let kind = mob.kind;
        if killed {
            mob.dying_ticks = Some(DEATH_REMOVE_TICKS);
            mob.swelling = false;
        }
        let hurt_yaw = (-dx).atan2(dz).to_degrees() as f32;
        self.broadcast_monster_damage(entity_id, attacker_eid, hurt_yaw);
        if killed {
            self.play_monster_sound(pos, kind.death_sound(), 1.0, 1.0);
            self.broadcast_monster_event(entity_id, ENTITY_EVENT_DEATH);
            self.drop_monster_loot(kind, pos);
            self.spawn_xp_orbs([pos[0], pos[1] + 0.5, pos[2]], HOSTILE_XP_REWARD);
        } else {
            self.play_monster_sound(pos, kind.hurt_sound(), 1.0, 1.0);
        }
        true
    }

    /// Ticks every hostile monster, natural night spawning, arrows, and viewer sync.
    pub(super) fn tick_monsters(&mut self) {
        if self.difficulty == Difficulty::Peaceful {
            if !self.monsters.is_empty() {
                self.despawn_all_monsters();
            }
            self.tick_arrows();
            return;
        }
        if !self.monster_types.any_registered() {
            return;
        }
        self.maybe_spawn_natural_monster();

        let targets: Vec<(ConnectionId, [f64; 3])> = self
            .players
            .iter()
            .filter(|(_, p)| !p.health.dead && takes_damage(p.game_mode))
            .map(|(id, p)| (*id, p.position))
            .collect();
        let night = is_night_time(self.day_time);
        let difficulty = self.difficulty;

        let ids: Vec<i32> = self.monsters.keys().copied().collect();
        let mut to_remove = Vec::new();
        let mut melee_hits: Vec<(ConnectionId, f32, i32, [f64; 3], &'static str)> = Vec::new();
        let mut shots: Vec<(i32, [f64; 3], [f64; 3], f32)> = Vec::new();
        let mut explosions: Vec<(i32, [f64; 3])> = Vec::new();
        let mut sounds: Vec<([f64; 3], &'static str, f32)> = Vec::new();

        for eid in ids {
            let Some(mut mob) = self.monsters.remove(&eid) else {
                continue;
            };
            if let Some(left) = mob.dying_ticks {
                if left <= 1 {
                    to_remove.push(eid);
                    continue;
                }
                mob.dying_ticks = Some(left - 1);
                self.monsters.insert(eid, mob);
                continue;
            }

            mob.hurt_ticks = mob.hurt_ticks.saturating_sub(1);
            mob.attack_cooldown = mob.attack_cooldown.saturating_sub(1);
            mob.provoked_ticks = mob.provoked_ticks.saturating_sub(1);
            if mob.ambient_ticks <= 1 {
                if let Some(s) = mob.kind.ambient_sound() {
                    sounds.push((mob.position, s, 0.7));
                }
                mob.ambient_ticks = 180 + self.random.next_int() % 200;
            } else {
                mob.ambient_ticks -= 1;
            }

            // Undead sunlight burn (daytime + clear sky + not in water).
            if mob.kind.burns_in_sunlight() {
                let in_water = self.monster_in_fluid(mob.position);
                let exposed = !night && !in_water && self.is_sky_exposed(mob.position);
                if exposed != mob.on_fire {
                    mob.on_fire = exposed;
                    mob.fire_changed = true;
                    mob.meta_dirty = true;
                }
                if mob.on_fire {
                    mob.fire_damage_ticks += 1;
                    if mob.fire_damage_ticks >= 20 {
                        mob.fire_damage_ticks = 0;
                        mob.health = (mob.health - 1.0).max(0.0);
                        mob.meta_dirty = true;
                        sounds.push((mob.position, mob.kind.hurt_sound(), 0.7));
                        if mob.health <= 0.0 {
                            mob.dying_ticks = Some(DEATH_REMOVE_TICKS);
                            sounds.push((mob.position, mob.kind.death_sound(), 1.0));
                            self.broadcast_monster_event(eid, ENTITY_EVENT_DEATH);
                            self.monsters.insert(eid, mob);
                            continue;
                        }
                    }
                } else {
                    mob.fire_damage_ticks = 0;
                }
            }

            // Target selection (spiders are neutral during bright day unless provoked).
            let hostile_now = mob.kind != MonsterKind::Spider || night || mob.provoked_ticks > 0;
            let nearest = hostile_now
                .then(|| closest_target(mob.position, &targets, mob.kind.chase_range()))
                .flatten();

            let mut desired_vel = [0.0f64; 2];
            if let Some((tid, target_pos, dist)) = nearest {
                let dx = target_pos[0] - mob.position[0];
                let dy = (target_pos[1] + 1.2) - (mob.position[1] + mob.kind.bounds().1 * 0.8);
                let dz = target_pos[2] - mob.position[2];
                let horiz = (dx * dx + dz * dz).sqrt().max(0.001);
                mob.yaw = ((-dx).atan2(dz).to_degrees()) as f32;
                mob.pitch = (-dy).atan2(horiz).to_degrees() as f32;
                mob.wander_target = None;

                match mob.kind {
                    MonsterKind::Zombie | MonsterKind::Spider => {
                        let speed = mob.kind.move_speed();
                        if dist > 1.3 {
                            desired_vel = [dx / horiz * speed, dz / horiz * speed];
                        }
                        if dist <= 2.1 && mob.attack_cooldown == 0 {
                            mob.attack_cooldown = MELEE_COOLDOWN_TICKS;
                            melee_hits.push((
                                tid,
                                mob.kind.melee_damage(difficulty),
                                eid,
                                mob.position,
                                mob.kind.display_name(),
                            ));
                        }
                    }
                    MonsterKind::Skeleton => {
                        let speed = mob.kind.move_speed();
                        if dist > 10.0 {
                            desired_vel = [dx / horiz * speed, dz / horiz * speed];
                        } else if dist < 4.5 {
                            desired_vel = [-dx / horiz * speed * 0.7, -dz / horiz * speed * 0.7];
                        }
                        if dist <= 15.0 && mob.attack_cooldown == 0 {
                            mob.attack_cooldown = match difficulty {
                                Difficulty::Hard => 25,
                                Difficulty::Normal => 35,
                                _ => 40,
                            };
                            let arrow_dmg = match difficulty {
                                Difficulty::Hard => 4.0,
                                Difficulty::Normal => 3.0,
                                _ => 2.0,
                            };
                            shots.push((
                                eid,
                                [mob.position[0], mob.position[1] + 1.5, mob.position[2]],
                                [target_pos[0], target_pos[1] + 1.0, target_pos[2]],
                                arrow_dmg,
                            ));
                        }
                    }
                    MonsterKind::Creeper => {
                        let speed = mob.kind.move_speed();
                        if !mob.swelling && dist <= CREEPER_IGNITE_RANGE {
                            mob.swelling = true;
                            mob.swell_changed = true;
                            mob.meta_dirty = true;
                            sounds.push((mob.position, "minecraft:entity.creeper.primed", 1.0));
                        } else if mob.swelling && dist > CREEPER_CANCEL_RANGE {
                            mob.swelling = false;
                            mob.swell_changed = true;
                            mob.meta_dirty = true;
                        }
                        if mob.swelling {
                            mob.fuse_ticks += 1;
                            if mob.fuse_ticks >= CREEPER_FUSE_TICKS {
                                explosions.push((eid, mob.position));
                                continue; // creeper consumed by explosion
                            }
                        } else {
                            mob.fuse_ticks = mob.fuse_ticks.saturating_sub(1);
                            desired_vel = [dx / horiz * speed, dz / horiz * speed];
                        }
                    }
                }
            } else {
                // Cancel swelling if target vanished.
                if mob.swelling {
                    mob.swelling = false;
                    mob.swell_changed = true;
                    mob.meta_dirty = true;
                }
                mob.fuse_ticks = mob.fuse_ticks.saturating_sub(1);
                mob.pitch = 0.0;
                if let Some(target) = mob.wander_target {
                    let dx = target[0] - mob.position[0];
                    let dz = target[1] - mob.position[2];
                    let dist = (dx * dx + dz * dz).sqrt();
                    if dist < 0.4 {
                        mob.wander_target = None;
                        mob.idle_ticks = 40 + self.random.next_int() % 80;
                    } else {
                        let speed = mob.kind.move_speed() * 0.75;
                        mob.yaw = ((-dx).atan2(dz).to_degrees()) as f32;
                        desired_vel = [dx / dist * speed, dz / dist * speed];
                    }
                } else if mob.idle_ticks > 0 {
                    mob.idle_ticks -= 1;
                } else {
                    let angle = self.random.next_double() * std::f64::consts::TAU;
                    let radius = 3.0 + self.random.next_double() * 6.0;
                    mob.wander_target = Some([
                        mob.position[0] + angle.cos() * radius,
                        mob.position[2] + angle.sin() * radius,
                    ]);
                }
            }

            self.step_monster_physics(&mut mob, desired_vel);
            self.monsters.insert(eid, mob);
        }

        for (tid, dmg, attacker_eid, pos, name) in melee_hits {
            let _ =
                self.damage_player_from_entity(tid, dmg, attacker_eid, pos, None, Cause::Mob(name));
        }
        for (shooter_eid, from, target, dmg) in shots {
            self.spawn_arrow(shooter_eid, "Skeleton", from, target, dmg);
        }
        for (eid, pos) in explosions {
            self.remove_monster_for_viewers(eid);
            self.detonate_creeper(eid, pos);
        }
        for (pos, sound, vol) in sounds {
            self.play_monster_sound(pos, sound, vol, 1.0);
        }
        for eid in to_remove {
            self.remove_monster_for_viewers(eid);
        }

        self.track_monsters();
        self.tick_arrows();
    }

    fn detonate_creeper(&mut self, creeper_eid: i32, center: [f64; 3]) {
        let radius = CREEPER_EXPLOSION_RADIUS;
        let r_i = radius.ceil() as i32;
        let cx = center[0].floor() as i32;
        let cy = center[1].floor() as i32;
        let cz = center[2].floor() as i32;

        // Break blast-vulnerable blocks within spherical radius.
        let mut broken = Vec::new();
        for dy in -r_i..=r_i {
            for dz in -r_i..=r_i {
                for dx in -r_i..=r_i {
                    let dist = ((dx * dx + dy * dy + dz * dz) as f32).sqrt();
                    if dist > radius {
                        continue;
                    }
                    let (bx, by, bz) = (cx + dx, cy + dy, cz + dz);
                    let Some(state) = self.store.block(bx, by, bz) else {
                        continue;
                    };
                    if matches!(
                        self.source.tables.kind(state),
                        Some(StateKind::Air | StateKind::Fluid)
                    ) {
                        continue;
                    }
                    let blast_immune = self.source.tables.state_name(state).is_some_and(|n| {
                        n.starts_with("minecraft:bedrock")
                            || n.starts_with("minecraft:obsidian")
                            || n.starts_with("minecraft:crying_obsidian")
                            || n.starts_with("minecraft:barrier")
                    });
                    if !blast_immune {
                        broken.push((bx, by, bz));
                    }
                }
            }
        }
        let air_id = self
            .source
            .tables
            .state("minecraft:air")
            .map(|e| e.id)
            .unwrap_or(0);
        for &(bx, by, bz) in &broken {
            self.set_block((bx, by, bz), air_id);
        }
        let block_count = broken.len() as i32;

        // Send exact Official 26.3 EXPLODE (36) packet to nearby players + apply damage.
        let explode_ids = ExplodeIds {
            emitter: self
                .ids
                .particle_type_id("minecraft:explosion_emitter")
                .unwrap_or(29),
            poof: self.ids.particle_type_id("minecraft:poof").unwrap_or(69),
            smoke: self.ids.particle_type_id("minecraft:smoke").unwrap_or(72),
            sound: self
                .ids
                .sound_event_id("minecraft:entity.generic.explode")
                .unwrap_or(703),
        };

        let player_ids: Vec<ConnectionId> = self.players.keys().copied().collect();
        let blast_diam = f64::from(radius) * 2.0;
        let diff_scale = match self.difficulty {
            Difficulty::Easy => 0.5,
            Difficulty::Normal => 1.0,
            Difficulty::Hard => 1.5,
            Difficulty::Peaceful => 0.0,
        };
        for pid in player_ids {
            let Some(p) = self.players.get(&pid) else {
                continue;
            };
            let dx = p.position[0] - center[0];
            let dy = (p.position[1] + 0.9) - center[1];
            let dz = p.position[2] - center[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist > 64.0 {
                continue;
            }
            let (knockback, raw_dmg) = if dist < blast_diam {
                let exposure = (1.0 - dist / blast_diam).clamp(0.0, 1.0);
                let len = dist.max(0.01);
                let kb = [
                    dx / len * exposure * 0.9,
                    (dy / len * 0.5 + 0.5) * exposure * 0.9,
                    dz / len * exposure * 0.9,
                ];
                let dmg =
                    ((exposure * exposure + exposure) * 0.5 * 7.0 * blast_diam + 1.0) * diff_scale;
                (Some(kb), dmg as f32)
            } else {
                (None, 0.0)
            };
            let pkt = explode_packet(center, radius, block_count, knockback, explode_ids);
            if let Some(player) = self.players.get(&pid) {
                player.handle.send(Outgoing::Packet(pkt));
            }
            if raw_dmg > 0.0 {
                let _ = self.damage_player_from_entity(
                    pid,
                    raw_dmg,
                    creeper_eid,
                    center,
                    knockback,
                    Cause::Explosion("Creeper"),
                );
            }
        }
    }

    fn step_monster_physics(&self, mob: &mut Monster, desired_vel: [f64; 2]) {
        let prev_pos = mob.position;
        let prev_yaw = mob.yaw;
        let (hw, h) = mob.kind.bounds();
        let is_solid = |x: i32, y: i32, z: i32| self.is_monster_solid(x, y, z);

        let vx = if mob.hurt_ticks > 4 {
            mob.velocity[0] * 0.85
        } else {
            desired_vel[0]
        };
        let vz = if mob.hurt_ticks > 4 {
            mob.velocity[2] * 0.85
        } else {
            desired_vel[1]
        };
        mob.velocity[0] = vx;
        mob.velocity[2] = vz;

        let mut blocked = false;
        let mut need_jump = false;
        let try_x = mob.position[0] + vx;
        if box_clear(try_x, mob.position[1], mob.position[2], hw, h, &is_solid) {
            mob.position[0] = try_x;
        } else {
            blocked = true;
            if mob.on_ground
                && box_clear(
                    try_x,
                    mob.position[1] + 1.0,
                    mob.position[2],
                    hw,
                    h,
                    &is_solid,
                )
            {
                need_jump = true;
            }
        }
        let try_z = mob.position[2] + vz;
        if box_clear(mob.position[0], mob.position[1], try_z, hw, h, &is_solid) {
            mob.position[2] = try_z;
        } else {
            blocked = true;
            if mob.on_ground
                && box_clear(
                    mob.position[0],
                    mob.position[1] + 1.0,
                    try_z,
                    hw,
                    h,
                    &is_solid,
                )
            {
                need_jump = true;
            }
        }

        // Spiders climb vertical walls when blocked horizontally!
        if blocked && mob.kind == MonsterKind::Spider {
            mob.velocity[1] = 0.20;
            mob.on_ground = false;
        } else if need_jump && mob.on_ground {
            mob.velocity[1] = JUMP_VELOCITY;
            mob.on_ground = false;
        }

        if self.monster_in_fluid(mob.position) {
            mob.velocity[1] = (mob.velocity[1] + WATER_BUOYANCY).min(0.15);
            let ny = mob.position[1] + mob.velocity[1];
            if box_clear(mob.position[0], ny, mob.position[2], hw, h, &is_solid) {
                mob.position[1] = ny;
            }
            mob.on_ground = false;
        } else {
            let ny = mob.position[1] + mob.velocity[1];
            if mob.velocity[1] <= 0.0 {
                let below_y = (ny - BOX_EPS).floor() as i32;
                if footprint_solid(mob.position[0], below_y, mob.position[2], hw, &is_solid) {
                    mob.position[1] = f64::from(below_y + 1);
                    mob.velocity[1] = 0.0;
                    mob.on_ground = true;
                } else {
                    mob.position[1] = ny;
                    mob.velocity[1] = ((mob.velocity[1] - GRAVITY) * 0.98).max(-1.0);
                    mob.on_ground = false;
                }
            } else if box_clear(mob.position[0], ny, mob.position[2], hw, h, &is_solid) {
                mob.position[1] = ny;
                mob.velocity[1] = ((mob.velocity[1] - GRAVITY) * 0.98).max(-1.0);
                mob.on_ground = false;
            } else {
                mob.velocity[1] = 0.0;
                mob.on_ground = false;
            }
        }

        let moved_sq = (mob.position[0] - prev_pos[0]).powi(2)
            + (mob.position[1] - prev_pos[1]).powi(2)
            + (mob.position[2] - prev_pos[2]).powi(2);
        if moved_sq > 1e-6 || (mob.yaw - prev_yaw).abs() > 0.5 {
            mob.moved = true;
        }
    }

    pub(super) fn is_monster_solid(&self, x: i32, y: i32, z: i32) -> bool {
        let Some(state) = self.store.block(x, y, z) else {
            return false;
        };
        if matches!(
            self.source.tables.kind(state),
            Some(StateKind::Air | StateKind::Fluid)
        ) {
            return false;
        }
        self.source
            .tables
            .state_name(state)
            .is_none_or(|n| !is_passable_block(n))
    }

    fn monster_in_fluid(&self, pos: [f64; 3]) -> bool {
        self.store
            .block(
                pos[0].floor() as i32,
                pos[1].floor() as i32,
                pos[2].floor() as i32,
            )
            .and_then(|s| self.source.tables.kind(s))
            == Some(StateKind::Fluid)
    }

    fn is_sky_exposed(&self, pos: [f64; 3]) -> bool {
        let x = pos[0].floor() as i32;
        let z = pos[2].floor() as i32;
        let start_y = (pos[1] + 2.0).floor() as i32;
        for y in start_y..MAX_Y.min(start_y + 48) {
            if self.is_monster_solid(x, y, z) {
                return false;
            }
        }
        true
    }

    fn maybe_spawn_natural_monster(&mut self) {
        if self.tick == 0
            || !self.tick.is_multiple_of(NATURAL_HOSTILE_INTERVAL)
            || !is_night_time(self.day_time)
            || self.monsters.len() >= NATURAL_HOSTILE_CAP
            || self.players.is_empty()
        {
            return;
        }
        let Some(anchor) = self.players.values().next().map(|p| p.position) else {
            return;
        };
        let kind = MonsterKind::ALL[(self.random.next_int() as usize) % MonsterKind::ALL.len()];
        let angle = self.random.next_double() * std::f64::consts::TAU;
        let dist = 24.0 + self.random.next_double() * 24.0;
        let x = (anchor[0] + angle.cos() * dist).floor() as i32;
        let z = (anchor[2] + angle.sin() * dist).floor() as i32;
        let base_y = anchor[1].floor() as i32;
        for y in (base_y - 8..=base_y + 8).rev() {
            if self.is_monster_solid(x, y, z)
                && !self.is_monster_solid(x, y + 1, z)
                && !self.is_monster_solid(x, y + 2, z)
            {
                let _ = self.spawn_monster(
                    kind,
                    [f64::from(x) + 0.5, f64::from(y + 1), f64::from(z) + 0.5],
                );
                break;
            }
        }
    }

    fn drop_monster_loot(&mut self, kind: MonsterKind, pos: [f64; 3]) {
        let drop_pos = [pos[0], pos[1] + 0.5, pos[2]];
        let items: &[(&str, u16)] = match kind {
            MonsterKind::Zombie => &[(
                "minecraft:rotten_flesh",
                (self.random.next_int() % 3) as u16,
            )],
            MonsterKind::Skeleton => &[
                ("minecraft:bone", (self.random.next_int() % 3) as u16),
                ("minecraft:arrow", (self.random.next_int() % 3) as u16),
            ],
            MonsterKind::Spider => &[
                ("minecraft:string", (self.random.next_int() % 3) as u16),
                ("minecraft:spider_eye", (self.random.next_int() % 2) as u16),
            ],
            MonsterKind::Creeper => &[("minecraft:gunpowder", (self.random.next_int() % 3) as u16)],
        };
        for &(item, count) in items {
            if count == 0 {
                continue;
            }
            let max_stack = self.items.max_stack(item).unwrap_or(64);
            if let Ok(stack) = ItemStack::try_new(item, count, max_stack) {
                self.spawn_entity_drop(stack, drop_pos);
            }
        }
    }

    fn track_monsters(&mut self) {
        let types = self.monster_types;
        let bow_id = self.ids.item_id("minecraft:bow");
        for mob in self.monsters.values_mut() {
            let Some(entity_type) = types.get(mob.kind).and_then(|t| i32::try_from(t).ok()) else {
                continue;
            };
            let chunk = chunk_of(mob.position[0], mob.position[2]);
            let spawn = monster_spawn_packets(mob, entity_type, bow_id);
            let movement = mob
                .moved
                .then(|| monster_movement_packets(mob).map(Arc::new));
            let meta = mob
                .meta_dirty
                .then(|| Arc::new(monster_metadata_packet(mob)));
            mob.moved = false;
            mob.meta_dirty = false;
            mob.fire_changed = false;
            mob.swell_changed = false;

            for viewer in self.players.values_mut() {
                let visible = viewer.view.has_sent(chunk);
                let known = viewer.seen.contains(&mob.entity_id);
                if visible && !known {
                    if let Some(pkts) = &spawn {
                        for p in pkts {
                            viewer.handle.send(Outgoing::Packet(p.clone()));
                        }
                    }
                    viewer.seen.insert(mob.entity_id);
                } else if !visible && known {
                    viewer.seen.remove(&mob.entity_id);
                    viewer
                        .handle
                        .send(Outgoing::Packet(remove_entity(mob.entity_id)));
                } else if visible {
                    if let Some(pkts) = &movement {
                        for p in pkts {
                            viewer.handle.send(Outgoing::Shared(Arc::clone(p)));
                        }
                    }
                    if let Some(m) = &meta {
                        viewer.handle.send(Outgoing::Shared(Arc::clone(m)));
                    }
                }
            }
        }
    }

    fn remove_monster_for_viewers(&mut self, entity_id: i32) {
        let pkt = Arc::new(remove_entity(entity_id));
        for viewer in self.players.values_mut() {
            if viewer.seen.remove(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&pkt)));
            }
        }
    }

    fn broadcast_monster_event(&self, entity_id: i32, status: u8) {
        let mut body = Vec::with_capacity(5);
        body.extend(entity_id.to_be_bytes());
        body.push(status);
        let pkt = Arc::new(Packet {
            id: clientbound::ENTITY_EVENT,
            body,
        });
        for viewer in self.players.values() {
            if viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&pkt)));
            }
        }
    }

    fn broadcast_monster_damage(&self, entity_id: i32, attacker_eid: i32, hurt_yaw: f32) {
        let mut dmg_body = Vec::new();
        put_varint(entity_id as u32, &mut dmg_body);
        put_varint(0, &mut dmg_body);
        put_varint((attacker_eid + 1) as u32, &mut dmg_body);
        put_varint((attacker_eid + 1) as u32, &mut dmg_body);
        dmg_body.push(0);
        let dmg = Arc::new(Packet {
            id: clientbound::DAMAGE_EVENT,
            body: dmg_body,
        });

        let mut hurt_body = Vec::new();
        put_varint(entity_id as u32, &mut hurt_body);
        hurt_body.extend(hurt_yaw.to_be_bytes());
        let hurt = Arc::new(Packet {
            id: clientbound::HURT_ANIMATION,
            body: hurt_body,
        });
        for viewer in self.players.values() {
            if viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&dmg)));
                viewer.handle.send(Outgoing::Shared(Arc::clone(&hurt)));
            }
        }
    }

    pub(super) fn play_monster_sound(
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
        put_varint(SOUND_SOURCE_HOSTILE, &mut body);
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
            let d2 = (viewer.position[0] - pos[0]).powi(2)
                + (viewer.position[1] - pos[1]).powi(2)
                + (viewer.position[2] - pos[2]).powi(2);
            if d2 <= max_sq {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&pkt)));
            }
        }
    }
}

fn closest_target(
    from: [f64; 3],
    targets: &[(ConnectionId, [f64; 3])],
    max_range: f64,
) -> Option<(ConnectionId, [f64; 3], f64)> {
    let mut best = None;
    let mut best_sq = max_range * max_range;
    for &(id, pos) in targets {
        let d2 =
            (pos[0] - from[0]).powi(2) + (pos[1] - from[1]).powi(2) + (pos[2] - from[2]).powi(2);
        if d2 <= best_sq {
            best_sq = d2;
            best = Some((id, pos, d2.sqrt()));
        }
    }
    best
}

fn footprint_solid<F>(x: f64, y: i32, z: f64, hw: f64, is_solid: &F) -> bool
where
    F: Fn(i32, i32, i32) -> bool,
{
    let min_x = (x - hw + BOX_EPS).floor() as i32;
    let max_x = (x + hw - BOX_EPS).floor() as i32;
    let min_z = (z - hw + BOX_EPS).floor() as i32;
    let max_z = (z + hw - BOX_EPS).floor() as i32;
    for bz in min_z..=max_z {
        for bx in min_x..=max_x {
            if is_solid(bx, y, bz) {
                return true;
            }
        }
    }
    false
}
