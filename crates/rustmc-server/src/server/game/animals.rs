//! Passive animals — starting with a complete implementation of the cow
//! (`minecraft:cow`): wandering, terrain stepping, water bobbing, following
//! wheat, feeding, breeding calves, calf growth, milking with a bucket,
//! attacking with damage/knockback/panic, and adult-only leather & beef drops.
//!
//! Why: a living overworld needs real mobs with full interaction loops rather
//! than static props. Implementing one animal completely establishes the entity
//! lifecycle, metadata, AI, and interaction patterns for future mobs.
//! Done: `minecraft:cow` spawn/track/remove per viewer chunk; random wandering,
//! 1-block step-up, gravity, and water buoyancy; wheat tempting within 10
//! blocks; `serverbound::INTERACT` feeding (love mode, `Entity Event 18`
//! hearts, breeding two adults into a baby cow with `is_baby` metadata index 16
//! and 6,000-tick cooldown, baby growth acceleration) and bucket milking;
//! `serverbound::ATTACK` damage, 10-tick hurt immunity, knockback, panic,
//! `Damage Event`, `Hurt Animation`, `Entity Event 3` death, 20-tick corpse
//! removal, and adult-only `0..=2` leather + `1..=3` raw beef drops; natural
//! herd spawning on grass and `minecraft:cow_spawn_egg` / `/summon cow`.
//! Not done: entity persistence across server restarts, XP orb entities on
//! breeding/death, fire/burning cooked-beef smelting, and looting enchantments.
//!
//! Sources: `minecraft:cow` entity type ID (`30`), adult/baby `Set Entity Data`
//! bytes (`index 9` float health `10.0`, `index 16` bool `is_baby`), 26.3
//! `serverbound::INTERACT` (`eid + hand + LpVec3 + secondary`) and `ATTACK`
//! (`eid`), `Entity Event 18`/`3`, `Damage Event`, `entity.cow.*` sounds,
//! bucket milking, breeding, and baby 0-drop rules were all measured live on
//! the official Java 26.3 server (docs/PROVENANCE.md); vanilla loot bounds
//! from `data/minecraft/loot_table/entities/cow.json`; minecraft.wiki `Cow`.

mod packets;

use std::sync::Arc;

use packets::{
    cow_metadata_packet, cow_movement_packets, cow_spawn_packets, decode_attack, decode_interact,
    remove_entity,
};

use super::Game;
use super::blocks::EYE_HEIGHT;

/// Eye height of a sneaking player in blocks.
const SNEAK_EYE_HEIGHT: f64 = 1.27;
use crate::chunk_adapter::StateKind;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of;
use crate::world::inventory::OFF_HAND_SLOT;

/// Registry name of the cow entity type.
pub const COW_ENTITY_TYPE: &str = "minecraft:cow";
/// Item name that tempts and breeds cows.
pub const COW_FOOD_ITEM: &str = "minecraft:wheat";
/// Spawn egg item name for cows.
pub const COW_SPAWN_EGG: &str = "minecraft:cow_spawn_egg";

/// Adult cow maximum health (5 hearts).
pub const COW_MAX_HEALTH: f32 = 10.0;
/// Growth duration of a newly bred baby cow in ticks (20 minutes).
pub const BABY_AGE_TICKS: i32 = -24_000;
/// Duration of love mode after feeding wheat (30 seconds).
pub const LOVE_DURATION_TICKS: u32 = 600;
/// Cooldown after breeding before an adult cow can breed again (5 minutes).
pub const BREED_COOLDOWN_TICKS: u32 = 6_000;
/// Invulnerability frames after taking damage.
pub const HURT_IMMUNITY_TICKS: u32 = 10;
/// Delay between death (`health <= 0`) and entity removal (1 second).
pub const DEATH_REMOVE_TICKS: u32 = 20;
/// Duration of panic fleeing after taking damage (3 seconds).
pub const PANIC_TICKS: u32 = 60;
/// Ticks spent close to a mate before spawning a calf.
pub const MATE_COMPLETE_TICKS: u32 = 20;

/// Distance within which a cow follows a player holding wheat.
pub const TEMPT_RANGE: f64 = 10.0;
/// Distance at which a tempted cow stops approaching the player.
const TEMPT_STOP_RANGE: f64 = 2.2;
/// Distance within which a cow in love seeks another cow in love.
pub const BREED_SEARCH_RANGE: f64 = 8.0;
/// Distance at which two cows in love can complete breeding.
const BREED_MATE_RANGE: f64 = 1.8;
/// Maximum eye-to-cow distance for `INTERACT`.
pub const INTERACT_REACH: f64 = 4.5;
/// Maximum eye-to-cow distance for `ATTACK`.
pub const ATTACK_REACH: f64 = 5.0;

/// Walking speed in blocks per tick (~2.0 blocks/s).
const WALK_SPEED: f64 = 0.10;
/// Speed while following wheat (~2.5 blocks/s).
const TEMPT_SPEED: f64 = 0.125;
/// Fleeing speed while panicking (~4.0 blocks/s).
const PANIC_SPEED: f64 = 0.20;
/// Downward gravity acceleration in blocks per tick squared.
const GRAVITY: f64 = 0.08;
/// Upward buoyancy step when feet are in water.
const WATER_BUOYANCY: f64 = 0.05;
/// Horizontal knockback speed applied when struck.
const KNOCKBACK_HORIZONTAL: f64 = 0.35;
/// Upward knockback speed applied when struck.
const KNOCKBACK_VERTICAL: f64 = 0.25;
/// Adult cow half-width and height for bounding-box checks.
const ADULT_HALF_WIDTH: f64 = 0.45;
const ADULT_HEIGHT: f64 = 1.4;
/// Baby cow half-width and height.
const BABY_HALF_WIDTH: f64 = 0.225;
const BABY_HEIGHT: f64 = 0.7;

/// Entity Event status bytes verified live on Official 26.3.
pub const ENTITY_EVENT_DEATH: u8 = 3;
pub const ENTITY_EVENT_LOVE_HEARTS: u8 = 18;

/// `SoundSource.NEUTRAL` ordinal in clientbound `Sound Effect` (measured `6`).
const SOUND_SOURCE_NEUTRAL: u32 = 6;
/// Hearing radius for volume `<= 1.0`.
const SOUND_BASE_RANGE: f64 = 16.0;
const SOUND_COORD_SCALE: i32 = 8;
/// Cow hurt/death/ambient sound volume measured on Official 26.3 (`0x3ecccccd`).
const COW_SOUND_VOLUME: f32 = 0.4;

/// Maximum naturally spawned cows kept per loaded world.
const NATURAL_COW_CAP: usize = 12;
/// Ticks between natural passive-cow spawn attempts.
const NATURAL_SPAWN_INTERVAL: u64 = 200;

/// One live cow entity in the world.
#[derive(Debug, Clone)]
pub(super) struct Cow {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub health: f32,
    /// Negative while a baby (`-24000..0`), `0` once adult.
    pub age: i32,
    pub in_love_ticks: u32,
    pub breed_cooldown: u32,
    pub mate_ticks: u32,
    pub hurt_ticks: u32,
    pub panic_ticks: u32,
    pub panic_dir: [f64; 2],
    pub dying_ticks: Option<u32>,
    pub wander_target: Option<[f64; 2]>,
    pub idle_ticks: u32,
    pub ambient_ticks: u32,
    pub moved: bool,
    pub meta_dirty: bool,
}

impl Cow {
    pub fn is_baby(&self) -> bool {
        self.age < 0
    }

    pub fn is_alive(&self) -> bool {
        self.dying_ticks.is_none() && self.health > 0.0
    }

    fn bounds(&self) -> (f64, f64) {
        if self.is_baby() {
            (BABY_HALF_WIDTH, BABY_HEIGHT)
        } else {
            (ADULT_HALF_WIDTH, ADULT_HEIGHT)
        }
    }

    /// Distance squared from `eye` to this cow's axis-aligned bounding box.
    fn distance_sq_to_eye(&self, eye: [f64; 3]) -> f64 {
        let (hw, h) = self.bounds();
        let cx = eye[0].clamp(self.position[0] - hw, self.position[0] + hw);
        let cy = eye[1].clamp(self.position[1], self.position[1] + h);
        let cz = eye[2].clamp(self.position[2] - hw, self.position[2] + hw);
        let dx = eye[0] - cx;
        let dy = eye[1] - cy;
        let dz = eye[2] - cz;
        dx * dx + dy * dy + dz * dz
    }
}

/// Base melee attack damage of a held item (vanilla values).
pub fn weapon_damage(item: Option<&str>) -> f32 {
    match item {
        Some("minecraft:wooden_sword" | "minecraft:golden_sword") => 4.0,
        Some("minecraft:stone_sword") => 5.0,
        Some("minecraft:iron_sword") => 6.0,
        Some("minecraft:diamond_sword") => 7.0,
        Some("minecraft:netherite_sword") => 8.0,
        Some("minecraft:wooden_axe" | "minecraft:golden_axe") => 7.0,
        Some("minecraft:stone_axe" | "minecraft:iron_axe" | "minecraft:diamond_axe") => 9.0,
        Some("minecraft:netherite_axe") => 10.0,
        Some("minecraft:trident") => 9.0,
        Some("minecraft:mace") => 6.0,
        Some(name) if name.ends_with("_pickaxe") => 4.0,
        Some(name) if name.ends_with("_shovel") => 3.5,
        _ => 1.0,
    }
}

impl Game {
    /// Spawns a cow at `position` (adult when `baby == false`, calf when `true`).
    /// Returns the new entity ID, or `None` if `minecraft:cow` is not in the
    /// loaded entity-type registry.
    pub(super) fn spawn_cow(&mut self, position: [f64; 3], baby: bool) -> Option<i32> {
        self.cow_entity_type?;
        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let mut uuid = [0u8; 16];
        random_bytes(&mut uuid).ok()?;
        let yaw = (self.random.next_double() * 360.0 - 180.0) as f32;
        let idle_ticks = 20 + self.random.next_int() % 60;
        let ambient_ticks = 160 + self.random.next_int() % 160;
        self.cows.insert(
            entity_id,
            Cow {
                entity_id,
                uuid,
                position,
                velocity: [0.0; 3],
                yaw,
                pitch: 0.0,
                on_ground: false,
                health: COW_MAX_HEALTH,
                age: if baby { BABY_AGE_TICKS } else { 0 },
                in_love_ticks: 0,
                breed_cooldown: 0,
                mate_ticks: 0,
                hurt_ticks: 0,
                panic_ticks: 0,
                panic_dir: [1.0, 0.0],
                dying_ticks: None,
                wander_target: None,
                idle_ticks,
                ambient_ticks,
                moved: true,
                meta_dirty: false,
            },
        );
        Some(entity_id)
    }

    /// Handles `serverbound::INTERACT` (feeding wheat or milking a cow).
    pub(super) fn interact_entity(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let packet = decode_interact(body).ok_or(super::blocks::MALFORMED)?;
        let Some(player) = self.players.get(&id) else {
            return Ok(());
        };
        if player.health.dead || player.game_mode == GameMode::Spectator {
            return Ok(());
        }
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
        let slot = if packet.hand == 0 {
            player.inventory.held_slot()
        } else {
            OFF_HAND_SLOT
        };
        let held_item = player.inventory.get_slot(slot).map(|s| s.item().to_owned());
        let survival = player.game_mode == GameMode::Survival;

        let Some(cow) = self.cows.get(&packet.entity_id) else {
            return Ok(());
        };
        if !cow.is_alive() || cow.distance_sq_to_eye(eye) > INTERACT_REACH * INTERACT_REACH {
            return Ok(());
        }
        let cow_pos = cow.position;
        let is_baby = cow.is_baby();
        let can_breed = !is_baby && cow.breed_cooldown == 0 && cow.in_love_ticks == 0;

        match held_item.as_deref() {
            Some(COW_FOOD_ITEM) => {
                if can_breed {
                    if let Some(cow) = self.cows.get_mut(&packet.entity_id) {
                        cow.in_love_ticks = LOVE_DURATION_TICKS;
                    }
                    self.broadcast_cow_event(packet.entity_id, ENTITY_EVENT_LOVE_HEARTS);
                    if survival {
                        self.consume_player_slot(id, slot);
                    }
                } else if is_baby {
                    let grew_up = if let Some(cow) = self.cows.get_mut(&packet.entity_id) {
                        let boost = ((-cow.age) / 10).max(20);
                        cow.age = (cow.age + boost).min(0);
                        let grown = !cow.is_baby();
                        if grown {
                            cow.meta_dirty = true;
                        }
                        grown
                    } else {
                        false
                    };
                    let _ = grew_up;
                    self.broadcast_cow_event(packet.entity_id, ENTITY_EVENT_LOVE_HEARTS);
                    if survival {
                        self.consume_player_slot(id, slot);
                    }
                }
            }
            Some("minecraft:bucket") if !is_baby => {
                self.play_cow_sound(cow_pos, "minecraft:entity.cow.milk", 1.0, 1.0);
                self.give_milk_bucket(id, slot, survival);
            }
            _ => {}
        }
        Ok(())
    }

    /// Handles `serverbound::ATTACK` on a cow: damage, knockback, panic, death,
    /// and adult-only drops.
    pub(super) fn attack_entity(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let entity_id = decode_attack(body).ok_or(super::blocks::MALFORMED)?;
        let Some(player) = self.players.get(&id) else {
            return Ok(());
        };
        if player.health.dead || player.game_mode == GameMode::Spectator {
            return Ok(());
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

        let Some(cow) = self.cows.get_mut(&entity_id) else {
            return Ok(());
        };
        if !cow.is_alive()
            || cow.hurt_ticks > 0
            || cow.distance_sq_to_eye(eye) > ATTACK_REACH * ATTACK_REACH
        {
            return Ok(());
        }

        cow.health = (cow.health - damage).max(0.0);
        cow.hurt_ticks = HURT_IMMUNITY_TICKS;
        let dx = cow.position[0] - attacker_pos[0];
        let dz = cow.position[2] - attacker_pos[2];
        let len = (dx * dx + dz * dz).sqrt().max(0.001);
        let nx = dx / len;
        let nz = dz / len;
        cow.velocity[0] = nx * KNOCKBACK_HORIZONTAL;
        cow.velocity[1] = KNOCKBACK_VERTICAL;
        cow.velocity[2] = nz * KNOCKBACK_HORIZONTAL;
        cow.on_ground = false;
        cow.panic_ticks = PANIC_TICKS;
        cow.panic_dir = [nx, nz];
        cow.wander_target = None;
        cow.moved = true;
        cow.meta_dirty = true;

        let killed = cow.health <= 0.0;
        let cow_pos = cow.position;
        let was_baby = cow.is_baby();
        if killed {
            cow.dying_ticks = Some(DEATH_REMOVE_TICKS);
            cow.in_love_ticks = 0;
            cow.mate_ticks = 0;
        }
        let hurt_yaw = (-dx).atan2(dz).to_degrees() as f32;

        self.broadcast_cow_damage(entity_id, attacker_eid, hurt_yaw);
        if killed {
            self.play_cow_sound(cow_pos, "minecraft:entity.cow.death", COW_SOUND_VOLUME, 1.0);
            self.broadcast_cow_event(entity_id, ENTITY_EVENT_DEATH);
            if !was_baby {
                self.drop_cow_loot(cow_pos);
            }
        } else {
            self.play_cow_sound(cow_pos, "minecraft:entity.cow.hurt", COW_SOUND_VOLUME, 1.0);
        }
        Ok(())
    }

    /// Ticks every cow's AI, breeding, physics, natural spawning, and viewer
    /// synchronization.
    pub(super) fn tick_animals(&mut self) {
        if self.cow_entity_type.is_none() {
            return;
        }
        self.maybe_spawn_natural_cow();

        // Snapshot living players holding wheat (tempt targets).
        let wheat_holders: Vec<[f64; 3]> = self
            .players
            .values()
            .filter(|p| {
                !p.health.dead
                    && p.game_mode != GameMode::Spectator
                    && (p.inventory.held_item().map(ItemStack::item) == Some(COW_FOOD_ITEM)
                        || p.inventory.get_slot(OFF_HAND_SLOT).map(ItemStack::item)
                            == Some(COW_FOOD_ITEM))
            })
            .map(|p| p.position)
            .collect();

        // Snapshot adult cows currently in love for mate lookup.
        let in_love: Vec<(i32, [f64; 3])> = self
            .cows
            .values()
            .filter(|c| c.is_alive() && !c.is_baby() && c.in_love_ticks > 0)
            .map(|c| (c.entity_id, c.position))
            .collect();

        let ids: Vec<i32> = self.cows.keys().copied().collect();
        let mut to_remove = Vec::new();
        let mut hearts_to_send = Vec::new();
        let mut breeds: Vec<(i32, i32, [f64; 3])> = Vec::new();
        let mut moos: Vec<[f64; 3]> = Vec::new();

        for eid in ids {
            let Some(mut cow) = self.cows.remove(&eid) else {
                continue;
            };
            if let Some(left) = cow.dying_ticks {
                if left <= 1 {
                    to_remove.push(eid);
                    continue;
                }
                cow.dying_ticks = Some(left - 1);
                self.cows.insert(eid, cow);
                continue;
            }

            // Timers and calf growth.
            if cow.age < 0 {
                cow.age += 1;
                if cow.age == 0 {
                    cow.meta_dirty = true;
                }
            }
            cow.hurt_ticks = cow.hurt_ticks.saturating_sub(1);
            cow.breed_cooldown = cow.breed_cooldown.saturating_sub(1);
            cow.panic_ticks = cow.panic_ticks.saturating_sub(1);
            if cow.in_love_ticks > 0 {
                cow.in_love_ticks -= 1;
                if cow.in_love_ticks % 10 == 0 {
                    hearts_to_send.push(eid);
                }
            } else {
                cow.mate_ticks = 0;
            }
            if cow.ambient_ticks <= 1 {
                moos.push(cow.position);
                cow.ambient_ticks = 160 + self.random.next_int() % 160;
            } else {
                cow.ambient_ticks -= 1;
            }

            // Decide steering goal (priority: panic > breeding > wheat tempt > wander).
            let mut desired_vel = [0.0f64; 2];
            if cow.panic_ticks > 0 {
                desired_vel = [
                    cow.panic_dir[0] * PANIC_SPEED,
                    cow.panic_dir[1] * PANIC_SPEED,
                ];
                cow.yaw = yaw_toward(cow.panic_dir[0], cow.panic_dir[1]);
                cow.pitch = 0.0;
            } else if !cow.is_baby() && cow.in_love_ticks > 0 {
                if let Some((mate_id, mate_pos)) = closest_mate(eid, cow.position, &in_love) {
                    let dx = mate_pos[0] - cow.position[0];
                    let dz = mate_pos[2] - cow.position[2];
                    let dist = (dx * dx + dz * dz).sqrt();
                    cow.yaw = yaw_toward(dx, dz);
                    cow.pitch = 0.0;
                    if dist > BREED_MATE_RANGE {
                        desired_vel = [dx / dist * WALK_SPEED, dz / dist * WALK_SPEED];
                    } else {
                        cow.mate_ticks += 1;
                        if cow.mate_ticks >= MATE_COMPLETE_TICKS && eid < mate_id {
                            breeds.push((
                                eid,
                                mate_id,
                                [
                                    (cow.position[0] + mate_pos[0]) * 0.5,
                                    cow.position[1].max(mate_pos[1]),
                                    (cow.position[2] + mate_pos[2]) * 0.5,
                                ],
                            ));
                        }
                    }
                }
            } else if let Some(holder) = closest_player(cow.position, &wheat_holders, TEMPT_RANGE) {
                let dx = holder[0] - cow.position[0];
                let dy = (holder[1] + 1.0) - (cow.position[1] + cow.bounds().1 * 0.75);
                let dz = holder[2] - cow.position[2];
                let horiz = (dx * dx + dz * dz).sqrt();
                cow.yaw = yaw_toward(dx, dz);
                cow.pitch = (-dy).atan2(horiz.max(0.01)).to_degrees() as f32;
                cow.wander_target = None;
                if horiz > TEMPT_STOP_RANGE {
                    desired_vel = [dx / horiz * TEMPT_SPEED, dz / horiz * TEMPT_SPEED];
                }
            } else {
                cow.pitch = 0.0;
                if let Some(target) = cow.wander_target {
                    let dx = target[0] - cow.position[0];
                    let dz = target[1] - cow.position[2];
                    let dist = (dx * dx + dz * dz).sqrt();
                    if dist < 0.35 {
                        cow.wander_target = None;
                        cow.idle_ticks = 40 + self.random.next_int() % 80;
                    } else {
                        cow.yaw = yaw_toward(dx, dz);
                        desired_vel = [dx / dist * WALK_SPEED, dz / dist * WALK_SPEED];
                    }
                } else if cow.idle_ticks > 0 {
                    cow.idle_ticks -= 1;
                } else {
                    let angle = self.random.next_double() * std::f64::consts::TAU;
                    let radius = 2.0 + self.random.next_double() * 5.0;
                    cow.wander_target = Some([
                        cow.position[0] + angle.cos() * radius,
                        cow.position[2] + angle.sin() * radius,
                    ]);
                }
            }

            self.step_cow_physics(&mut cow, desired_vel);
            self.cows.insert(eid, cow);
        }

        // Complete breeding pairs (spawn baby cow, set 5-min cooldown on both parents).
        for (a, b, mid) in breeds {
            let both_ready = self.cows.get(&a).is_some_and(|c| c.in_love_ticks > 0)
                && self.cows.get(&b).is_some_and(|c| c.in_love_ticks > 0);
            if !both_ready {
                continue;
            }
            for parent in [a, b] {
                if let Some(c) = self.cows.get_mut(&parent) {
                    c.in_love_ticks = 0;
                    c.mate_ticks = 0;
                    c.breed_cooldown = BREED_COOLDOWN_TICKS;
                }
                self.broadcast_cow_event(parent, ENTITY_EVENT_LOVE_HEARTS);
            }
            let _ = self.spawn_cow(mid, true);
        }

        for eid in hearts_to_send {
            self.broadcast_cow_event(eid, ENTITY_EVENT_LOVE_HEARTS);
        }
        for pos in moos {
            self.play_cow_sound(pos, "minecraft:entity.cow.ambient", COW_SOUND_VOLUME, 1.0);
        }
        for eid in to_remove {
            self.remove_cow_for_viewers(eid);
        }

        self.track_animals();
    }

    fn step_cow_physics(&self, cow: &mut Cow, desired_vel: [f64; 2]) {
        let prev_pos = cow.position;
        let prev_yaw = cow.yaw;
        // Blend knockback decay with AI steering.
        let vx = if cow.hurt_ticks > 4 {
            cow.velocity[0] * 0.85
        } else {
            desired_vel[0]
        };
        let vz = if cow.hurt_ticks > 4 {
            cow.velocity[2] * 0.85
        } else {
            desired_vel[1]
        };
        cow.velocity[0] = vx;
        cow.velocity[2] = vz;

        let nx = cow.position[0] + vx;
        let nz = cow.position[2] + vz;
        let bx = nx.floor() as i32;
        let by = cow.position[1].floor() as i32;
        let bz = nz.floor() as i32;

        if self.cow_can_stand_at(bx, by, bz) {
            cow.position[0] = nx;
            cow.position[2] = nz;
        } else if cow.on_ground && self.cow_can_stand_at(bx, by + 1, bz) {
            // 1-block step-up onto ledges.
            cow.position[0] = nx;
            cow.position[1] = f64::from(by + 1);
            cow.position[2] = nz;
        } else {
            // Blocked by wall: clear wander target or reverse panic heading.
            cow.wander_target = None;
            if cow.panic_ticks > 0 {
                cow.panic_dir = [-cow.panic_dir[0], -cow.panic_dir[1]];
            }
        }

        // Water buoyancy or gravity.
        let fx = cow.position[0].floor() as i32;
        let fy = cow.position[1].floor() as i32;
        let fz = cow.position[2].floor() as i32;
        if self.block_kind_at(fx, fy, fz) == StateKind::Fluid {
            cow.velocity[1] = (cow.velocity[1] + WATER_BUOYANCY).min(0.15);
            cow.position[1] += cow.velocity[1];
            cow.on_ground = false;
        } else {
            cow.velocity[1] = (cow.velocity[1] - GRAVITY).max(-1.0);
            let ny = cow.position[1] + cow.velocity[1];
            let below_y = ny.floor() as i32;
            if cow.velocity[1] <= 0.0 && self.is_solid_support(fx, below_y, fz) {
                cow.position[1] = f64::from(below_y + 1);
                cow.velocity[1] = 0.0;
                cow.on_ground = true;
            } else {
                cow.position[1] = ny;
                cow.on_ground = false;
            }
        }

        let moved_sq = (cow.position[0] - prev_pos[0]).powi(2)
            + (cow.position[1] - prev_pos[1]).powi(2)
            + (cow.position[2] - prev_pos[2]).powi(2);
        if moved_sq > 1e-6 || (cow.yaw - prev_yaw).abs() > 0.5 {
            cow.moved = true;
        }
    }

    fn block_kind_at(&self, x: i32, y: i32, z: i32) -> StateKind {
        self.store
            .block(x, y, z)
            .and_then(|s| self.source.tables.kind(s))
            .unwrap_or(StateKind::Air)
    }

    fn is_solid_support(&self, x: i32, y: i32, z: i32) -> bool {
        !matches!(
            self.block_kind_at(x, y, z),
            StateKind::Air | StateKind::Fluid
        )
    }

    fn cow_can_stand_at(&self, x: i32, y: i32, z: i32) -> bool {
        !self.is_solid_support(x, y, z) && !self.is_solid_support(x, y + 1, z)
    }

    fn maybe_spawn_natural_cow(&mut self) {
        if self.tick == 0
            || !self.tick.is_multiple_of(NATURAL_SPAWN_INTERVAL)
            || self.cows.len() >= NATURAL_COW_CAP
            || self.players.is_empty()
        {
            return;
        }
        let Some(anchor) = self.players.values().next().map(|p| p.position) else {
            return;
        };
        let angle = self.random.next_double() * std::f64::consts::TAU;
        let dist = 16.0 + self.random.next_double() * 16.0;
        let x = (anchor[0] + angle.cos() * dist).floor() as i32;
        let z = (anchor[2] + angle.sin() * dist).floor() as i32;
        let base_y = anchor[1].floor() as i32;
        for y in (base_y - 8..=base_y + 8).rev() {
            let Some(state) = self.store.block(x, y, z) else {
                continue;
            };
            let is_grass = self
                .source
                .tables
                .state_name(state)
                .is_some_and(|n| n.starts_with("minecraft:grass_block"));
            if is_grass && self.cow_can_stand_at(x, y + 1, z) {
                let _ = self.spawn_cow(
                    [f64::from(x) + 0.5, f64::from(y + 1), f64::from(z) + 0.5],
                    false,
                );
                break;
            }
        }
    }

    fn drop_cow_loot(&mut self, pos: [f64; 3]) {
        // Matches data/minecraft/loot_table/entities/cow.json:
        // 0..=2 minecraft:leather + 1..=3 minecraft:beef.
        let leather_count = (self.random.next_int() % 3) as u16;
        let beef_count = 1 + (self.random.next_int() % 3) as u16;
        for (item, count) in [
            ("minecraft:leather", leather_count),
            ("minecraft:beef", beef_count),
        ] {
            if count == 0 {
                continue;
            }
            let max_stack = self.items.max_stack(item).unwrap_or(64);
            if let Ok(stack) = ItemStack::try_new(item, count, max_stack) {
                self.spawn_entity_drop(stack, [pos[0], pos[1] + 0.5, pos[2]]);
            }
        }
    }

    fn consume_player_slot(&mut self, id: ConnectionId, slot: u8) {
        if let Some(player) = self.players.get_mut(&id) {
            let before = player.slots();
            let _ = player.inventory.consume(slot, 1);
            player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
        }
    }

    fn give_milk_bucket(&mut self, id: ConnectionId, slot: u8, survival: bool) {
        let max_stack = self.items.max_stack("minecraft:milk_bucket").unwrap_or(1);
        let Ok(milk) = ItemStack::try_new("minecraft:milk_bucket", 1, max_stack) else {
            return;
        };
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let before = player.slots();
        if survival {
            let count = player.inventory.get_slot(slot).map_or(0, ItemStack::count);
            if count <= 1 {
                let _ = player.inventory.set_slot(slot, Some(milk));
            } else {
                let _ = player.inventory.consume(slot, 1);
                let _ = player.inventory.grant_item(milk);
            }
        } else {
            let has_milk = player
                .slots()
                .iter()
                .any(|s| s.as_ref().map(ItemStack::item) == Some("minecraft:milk_bucket"));
            if !has_milk {
                let _ = player.inventory.grant_item(milk);
            }
        }
        player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
    }

    fn track_animals(&mut self) {
        let Some(entity_type) = self.cow_entity_type.and_then(|t| i32::try_from(t).ok()) else {
            return;
        };
        for cow in self.cows.values_mut() {
            let chunk = chunk_of(cow.position[0], cow.position[2]);
            let spawn = cow_spawn_packets(cow, entity_type);
            let movement = cow.moved.then(|| cow_movement_packets(cow).map(Arc::new));
            let meta = cow.meta_dirty.then(|| Arc::new(cow_metadata_packet(cow)));
            cow.moved = false;
            cow.meta_dirty = false;

            for viewer in self.players.values_mut() {
                let visible = viewer.view.has_sent(chunk);
                let known = viewer.seen.contains(&cow.entity_id);
                if visible && !known {
                    if let Some([add, data]) = &spawn {
                        viewer.handle.send(Outgoing::Packet(add.clone()));
                        viewer.handle.send(Outgoing::Packet(data.clone()));
                    }
                    viewer.seen.insert(cow.entity_id);
                } else if !visible && known {
                    viewer.seen.remove(&cow.entity_id);
                    viewer
                        .handle
                        .send(Outgoing::Packet(remove_entity(cow.entity_id)));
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

    fn remove_cow_for_viewers(&mut self, entity_id: i32) {
        let removed = Arc::new(remove_entity(entity_id));
        for viewer in self.players.values_mut() {
            if viewer.seen.remove(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&removed)));
            }
        }
    }

    fn broadcast_cow_event(&self, entity_id: i32, status: u8) {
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

    fn broadcast_cow_damage(&self, entity_id: i32, attacker_eid: i32, hurt_yaw: f32) {
        let mut dmg_body = Vec::new();
        put_varint(entity_id as u32, &mut dmg_body);
        put_varint(0, &mut dmg_body); // damage type ID (generic/player_attack fallback)
        put_varint((attacker_eid + 1) as u32, &mut dmg_body);
        put_varint((attacker_eid + 1) as u32, &mut dmg_body);
        dmg_body.push(0); // no source position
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

    fn play_cow_sound(&mut self, pos: [f64; 3], sound: &str, volume: f32, pitch: f32) {
        let Some(sound_id) = self.ids.sound_event_id(sound) else {
            return;
        };
        let seed = self.random.next_long();
        let mut body = Vec::new();
        put_varint(sound_id + 1, &mut body);
        put_varint(SOUND_SOURCE_NEUTRAL, &mut body);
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

fn yaw_toward(dx: f64, dz: f64) -> f32 {
    ((-dx).atan2(dz).to_degrees()) as f32
}

fn closest_player(from: [f64; 3], players: &[[f64; 3]], max_range: f64) -> Option<[f64; 3]> {
    let mut best = None;
    let mut best_sq = max_range * max_range;
    for &p in players {
        let d2 = (p[0] - from[0]).powi(2) + (p[1] - from[1]).powi(2) + (p[2] - from[2]).powi(2);
        if d2 <= best_sq {
            best_sq = d2;
            best = Some(p);
        }
    }
    best
}

fn closest_mate(
    self_id: i32,
    from: [f64; 3],
    in_love: &[(i32, [f64; 3])],
) -> Option<(i32, [f64; 3])> {
    let mut best = None;
    let mut best_sq = BREED_SEARCH_RANGE * BREED_SEARCH_RANGE;
    for &(oid, pos) in in_love {
        if oid == self_id {
            continue;
        }
        let d2 =
            (pos[0] - from[0]).powi(2) + (pos[1] - from[1]).powi(2) + (pos[2] - from[2]).powi(2);
        if d2 <= best_sq {
            best_sq = d2;
            best = Some((oid, pos));
        }
    }
    best
}
