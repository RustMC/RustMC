//! Passive animals: cow (`minecraft:cow`), pig (`minecraft:pig`), sheep
//! (`minecraft:sheep`), and chicken (`minecraft:chicken`) with species-specific
//! AI, tempting, breeding, milking, shearing, dyeing, grass grazing, egg laying,
//! slow-fall wing flapping, adult-only loot drops, and restart persistence.
//!
//! Why: a living Overworld needs the full farm-animal loop (food, wool, leather,
//! feathers, eggs, breeding herds that survive server restarts) built on one
//! shared entity lifecycle and AABB physics engine.
//! Done: `cow`, `pig`, `sheep`, and `chicken` spawn/track/remove per viewer
//! chunk; AABB walking, 1-block ledge jumping, water buoyancy, chicken
//! slow-fall; species food tempting and same-species breeding into baby mobs;
//! cow bucket milking; sheep shearing, 16-color dyeing, and grass grazing wool
//! regrowth; chicken periodic egg laying; `serverbound::ATTACK` damage,
//! knockback, panic, death animation, and vanilla adult-only loot drops;
//! natural passive spawning; spawn eggs & `/summon`; kept in the world's entity
//! files (`entity_files`). Only animals somebody sees move.
//! What the world does to them, and how they keep clear of it: `harm::mobs`.
//! TODO: pig saddling/carrot-on-a-stick riding, looting enchantments.
//!
//! Sources: entity type IDs (`cow=30`, `pig=101`, `sheep=114`, `chicken=26`),
//! `Set Entity Data` metadata bytes (health, `is_baby` index 16, sheep wool
//! byte index 18), `serverbound::INTERACT`/`ATTACK`, `Entity Event 3/10/18`,
//! `Damage Event`, and `entity.*` sound IDs were verified live on Official Java
//! 26.3 (`docs/PROVENANCE.md`); vanilla loot bounds from
//! `data/minecraft/loot_table/entities/{cow,pig,sheep,chicken}.json`;
//! minecraft.wiki `Cow`, `Pig`, `Sheep`, `Chicken`.

mod packets;
mod persist;
pub(super) mod physics;
mod species;

use std::collections::BTreeMap;
use std::sync::Arc;

use packets::{
    animal_metadata_packet, animal_movement_packets, animal_spawn_packets, decode_attack,
    decode_interact, remove_entity,
};
pub(super) use physics::is_passable_block;
pub(super) use species::{Animal, AnimalTypeIds};
pub use species::{AnimalKind, dye_color_of, weapon_damage, wool_item_of};

use super::Game;
use super::entity_files::{ChunkPos, Kept};
use super::explosion::blast::Blast;
use super::harm::{EASY_DROP, Exposure, Protection, Source};
use super::stride::{Legs, Stance};
use crate::chunk_adapter::StateKind;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of;
use crate::storage::mobs::SavedMob;
use crate::world::inventory::OFF_HAND_SLOT;

/// Growth duration of a newly bred baby animal in ticks (20 minutes).
pub const BABY_AGE_TICKS: i32 = -24_000;
/// Duration of love mode after feeding (30 seconds).
pub const LOVE_DURATION_TICKS: u32 = 600;
/// Cooldown after breeding before an adult can breed again (5 minutes).
pub const BREED_COOLDOWN_TICKS: u32 = 6_000;
/// Delay between death (`health <= 0`) and entity removal (1 second).
pub const DEATH_REMOVE_TICKS: u32 = 20;
/// Duration of panic fleeing after taking damage (3 seconds).
pub const PANIC_TICKS: u32 = 60;
/// Ticks spent close to a mate before spawning a baby.
pub const MATE_COMPLETE_TICKS: u32 = 20;
/// Minimum/range ticks between chicken egg lays (5..=10 minutes).
const EGG_LAY_MIN_TICKS: u32 = 6_000;
const EGG_LAY_RANGE_TICKS: u32 = 6_000;
/// Minimum/range ticks between sheared sheep grazing checks.
const GRAZE_MIN_TICKS: u32 = 100;
const GRAZE_RANGE_TICKS: u32 = 140;

/// Distance within which an animal follows a player holding its food.
pub const TEMPT_RANGE: f64 = 10.0;
const TEMPT_STOP_RANGE: f64 = 2.2;
/// Distance within which an animal in love seeks a same-species mate.
pub const BREED_SEARCH_RANGE: f64 = 12.0;
const BREED_MATE_RANGE: f64 = 1.8;
/// Maximum eye-to-animal distance for `INTERACT` and `ATTACK`.
pub const INTERACT_REACH: f64 = 4.5;
pub const ATTACK_REACH: f64 = 5.0;

const WALK_SPEED: f64 = 0.10;
const TEMPT_SPEED: f64 = 0.125;
const PANIC_SPEED: f64 = 0.20;
const KNOCKBACK_HORIZONTAL: f64 = 0.35;
const KNOCKBACK_VERTICAL: f64 = 0.25;

/// Entity Event status bytes verified live on Official 26.3.
pub const ENTITY_EVENT_DEATH: u8 = 3;
pub const ENTITY_EVENT_SHEEP_EAT: u8 = 10;
pub const ENTITY_EVENT_LOVE_HEARTS: u8 = 18;

const SOUND_SOURCE_NEUTRAL: u32 = 6;
const SOUND_BASE_RANGE: f64 = 16.0;
const SOUND_COORD_SCALE: i32 = 8;
const ANIMAL_SOUND_VOLUME: f32 = 0.4;
/// How fast a chicken falls, flapping its wings, as measured.
const CHICKEN_FALL: f64 = -0.114;

/// Maximum naturally spawned passive animals kept per loaded world.
const NATURAL_ANIMAL_CAP: usize = 20;
const NATURAL_SPAWN_INTERVAL: u64 = 200;

impl Game {
    /// Spawns a passive animal at `position`. Returns the new entity ID, or
    /// `None` if that species is not in the loaded entity-type registry.
    pub(super) fn spawn_animal(
        &mut self,
        kind: AnimalKind,
        position: [f64; 3],
        baby: bool,
        wool_color: Option<u8>,
    ) -> Option<i32> {
        self.animal_types.get(kind)?;
        let mut uuid = [0u8; 16];
        random_bytes(&mut uuid).ok()?;
        let yaw = (self.random.next_double() * 360.0 - 180.0) as f32;
        let color = wool_color.unwrap_or_else(|| {
            if kind == AnimalKind::Sheep {
                self.natural_sheep_color()
            } else {
                0
            }
        });
        let name = kind.entity_id_name();
        let mob = SavedMob::new(name, uuid, position, yaw, kind.max_health());
        let entity_id = self.add_animal(kind, mob, None);
        if let Some(animal) = self.animals.get_mut(&entity_id) {
            animal.age = if baby { BABY_AGE_TICKS } else { 0 };
            animal.wool_color = color;
            self.entity_work.note(entity_id, animal.chunk());
        }
        Some(entity_id)
    }

    /// Puts an animal into the world, new or as it was saved.
    pub(super) fn add_animal(
        &mut self,
        kind: AnimalKind,
        mob: SavedMob,
        saved_in: Option<ChunkPos>,
    ) -> i32 {
        let entity_id = self.take_entity_id();
        let exposure = Exposure::of_mob(&mob.other, mob.placed.position[1]);
        let mut animal = Animal {
            kind,
            entity_id,
            uuid: mob.placed.uuid,
            position: mob.placed.position,
            velocity: mob.placed.velocity,
            yaw: mob.yaw,
            pitch: mob.pitch,
            on_ground: mob.placed.on_ground,
            health: mob.health,
            age: 0,
            in_love_ticks: 0,
            breed_cooldown: 0,
            mate_ticks: 0,
            protection: Protection::default(),
            exposure,
            shown: exposure,
            panic_ticks: 0,
            panic_dir: [1.0, 0.0],
            dying_ticks: None,
            wander_target: None,
            idle_ticks: 20 + self.random.next_int() % 60,
            ambient_ticks: 160 + self.random.next_int() % 160,
            wool_color: 0,
            sheared: false,
            graze_ticks: GRAZE_MIN_TICKS + self.random.next_int() % GRAZE_RANGE_TICKS,
            egg_ticks: EGG_LAY_MIN_TICKS + self.random.next_int() % EGG_LAY_RANGE_TICKS,
            moved: true,
            meta_dirty: false,
            grew_up: false,
            other: Default::default(),
            saved_in,
        };
        animal.read_tags(mob.other);
        self.animals.insert(entity_id, animal);
        entity_id
    }

    fn natural_sheep_color(&mut self) -> u8 {
        // Vanilla natural wool distribution: ~81.8% white, 5% black/gray/light_gray,
        // 3% brown, 0.16% pink.
        let r = self.random.next_int() % 1000;
        if r < 818 {
            0 // white
        } else if r < 868 {
            15 // black
        } else if r < 918 {
            7 // gray
        } else if r < 968 {
            8 // light_gray
        } else if r < 998 {
            12 // brown
        } else {
            6 // pink
        }
    }

    /// Handles `serverbound::INTERACT` on passive animals: feeding/breeding,
    /// cow bucket milking, sheep shearing, and sheep dyeing.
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
        let eye = super::reach::eye_position(player.position, player.sneaking);
        let slot = if packet.hand == 0 {
            player.inventory.held_slot()
        } else {
            OFF_HAND_SLOT
        };
        let held_item = player.inventory.get_slot(slot).map(|s| s.item().to_owned());
        let survival = player.game_mode == GameMode::Survival;

        let Some(animal) = self.animals.get(&packet.entity_id) else {
            return Ok(());
        };
        if !animal.is_alive() || animal.distance_sq_to_eye(eye) > INTERACT_REACH * INTERACT_REACH {
            return Ok(());
        }
        let kind = animal.kind;
        let pos = animal.position;
        let is_baby = animal.is_baby();
        let sheared = animal.sheared;
        let wool_color = animal.wool_color;
        let can_breed = !is_baby && animal.breed_cooldown == 0 && animal.in_love_ticks == 0;

        let Some(item) = held_item.as_deref() else {
            return Ok(());
        };

        if kind.is_food(item) {
            if can_breed {
                if let Some(a) = self.animals.get_mut(&packet.entity_id) {
                    a.in_love_ticks = LOVE_DURATION_TICKS;
                }
                self.broadcast_animal_event(packet.entity_id, ENTITY_EVENT_LOVE_HEARTS);
                if survival {
                    self.consume_player_slot(id, slot);
                }
            } else if is_baby {
                if let Some(a) = self.animals.get_mut(&packet.entity_id) {
                    let boost = ((-a.age) / 10).max(20);
                    a.age = (a.age + boost).min(0);
                    if !a.is_baby() {
                        a.grew_up = true;
                        a.meta_dirty = true;
                    }
                }
                self.broadcast_animal_event(packet.entity_id, ENTITY_EVENT_LOVE_HEARTS);
                if survival {
                    self.consume_player_slot(id, slot);
                }
            }
        } else if kind == AnimalKind::Cow && item == "minecraft:bucket" && !is_baby {
            self.play_animal_sound(pos, "minecraft:entity.cow.milk", 1.0, 1.0);
            self.give_milk_bucket(id, slot, survival);
        } else if kind == AnimalKind::Sheep && item == "minecraft:shears" && !is_baby && !sheared {
            if let Some(a) = self.animals.get_mut(&packet.entity_id) {
                a.sheared = true;
                a.meta_dirty = true;
            }
            self.play_animal_sound(pos, "minecraft:entity.sheep.shear", 1.0, 1.0);
            let wool_count = 1 + (self.random.next_int() % 3) as u16;
            let wool_name = wool_item_of(wool_color);
            self.drop_item_stack(&wool_name, wool_count, [pos[0], pos[1] + 0.8, pos[2]]);
        } else if kind == AnimalKind::Sheep
            && let Some(new_color) = dye_color_of(item)
            && !sheared
            && new_color != wool_color
        {
            if let Some(a) = self.animals.get_mut(&packet.entity_id) {
                a.wool_color = new_color;
                a.meta_dirty = true;
            }
            if survival {
                self.consume_player_slot(id, slot);
            }
        }
        if let Some(animal) = self.animals.get(&packet.entity_id) {
            self.entity_work.note(packet.entity_id, animal.chunk());
        }
        Ok(())
    }

    /// Handles `serverbound::ATTACK` on a passive animal: damage, knockback,
    /// panic, death, and adult-only drops.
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
        let eye = super::reach::eye_position(player.position, player.sneaking);
        let damage = weapon_damage(player.inventory.held_item().map(ItemStack::item));

        let Some(animal) = self.animals.get_mut(&entity_id) else {
            if !self.try_attack_monster(id, entity_id) {
                let _ = self.try_attack_player(id, entity_id);
            }
            return Ok(());
        };
        if !animal.is_alive()
            || !animal.protection.lets_through(damage)
            || animal.distance_sq_to_eye(eye) > ATTACK_REACH * ATTACK_REACH
        {
            return Ok(());
        }

        let pos = animal.position;
        let grown = !animal.is_baby();
        let dx = pos[0] - attacker_pos[0];
        let dz = pos[2] - attacker_pos[2];
        let len = (dx * dx + dz * dz).sqrt().max(0.001);
        if animal.protection.is_over() {
            animal.velocity[0] = dx / len * KNOCKBACK_HORIZONTAL;
            animal.velocity[1] = KNOCKBACK_VERTICAL;
            animal.velocity[2] = dz / len * KNOCKBACK_HORIZONTAL;
        }
        let source = Source::Creature {
            id: attacker_eid,
            from: attacker_pos,
        };
        if self.hurt_animal(entity_id, damage, source) == Some(true) && grown {
            let xp = 1 + (self.random.next_int() % 3);
            self.spawn_xp_orbs([pos[0], pos[1] + 0.5, pos[2]], xp);
        }
        Ok(())
    }

    /// Takes health from a living animal, with its sound, look, flight and, if
    /// it is grown, drops. Returns whether it died, or `None` if an earlier hit
    /// still protected it.
    pub(super) fn hurt_animal(
        &mut self,
        entity_id: i32,
        damage: f32,
        source: Source,
    ) -> Option<bool> {
        let animal = self
            .animals
            .get_mut(&entity_id)
            .filter(|animal| animal.is_alive())?;
        let (damage, fresh) = animal.protection.take(damage, &source)?;
        animal.health = (animal.health - damage).max(0.0);
        match source {
            Source::Creature { from, .. } if fresh => {
                let dx = animal.position[0] - from[0];
                let dz = animal.position[2] - from[2];
                let len = (dx * dx + dz * dz).sqrt().max(0.001);
                animal.panic_dir = [dx / len, dz / len];
                animal.panic_ticks = PANIC_TICKS;
                animal.on_ground = false;
            }
            Source::World(hazard) if hazard.scares() => {
                if animal.panic_ticks == 0 {
                    let angle = self.random.next_double() * std::f64::consts::TAU;
                    animal.panic_dir = [angle.cos(), angle.sin()];
                }
                animal.panic_ticks = PANIC_TICKS;
            }
            _ => {}
        }
        animal.wander_target = None;
        animal.moved = true;
        animal.meta_dirty = true;

        let killed = animal.health <= 0.0;
        let pos = animal.position;
        let kind = animal.kind;
        let was_baby = animal.is_baby();
        let sheared = animal.sheared;
        let wool_color = animal.wool_color;
        let burning = animal.exposure.is_burning();
        if killed {
            animal.dying_ticks = Some(DEATH_REMOVE_TICKS);
            animal.in_love_ticks = 0;
            animal.mate_ticks = 0;
        }
        if killed {
            self.entity_work.note_gone(entity_id, animal);
        } else {
            self.entity_work.note(entity_id, animal.chunk());
        }

        match source {
            Source::Creature { id, from } if fresh => {
                let hurt_yaw = (from[0] - pos[0]).atan2(pos[2] - from[2]).to_degrees() as f32;
                self.broadcast_animal_damage(entity_id, id, hurt_yaw);
            }
            Source::World(hazard) if fresh => {
                self.broadcast_world_damage(None, entity_id, hazard);
            }
            _ => {}
        }
        if killed {
            self.play_animal_sound(pos, kind.death_sound(), ANIMAL_SOUND_VOLUME, 1.0);
            self.broadcast_animal_event(entity_id, ENTITY_EVENT_DEATH);
            if !was_baby {
                self.drop_animal_loot(kind, wool_color, sheared, burning, pos);
            }
        } else if fresh {
            self.play_animal_sound(pos, kind.hurt_sound(), ANIMAL_SOUND_VOLUME, 1.0);
        }
        Some(killed)
    }

    /// Hurts and pushes an animal in an explosion. It leaves no experience.
    pub(super) fn blast_animal(&mut self, id: i32, damage: f32, push: [f64; 3], blast: &Blast) {
        let Some(animal) = self.animals.get_mut(&id).filter(|animal| animal.is_alive()) else {
            return;
        };
        for (speed, push) in animal.velocity.iter_mut().zip(push) {
            *speed += push;
        }
        animal.on_ground = false;
        animal.moved = true;
        let source = Source::Creature {
            id: blast.source,
            from: blast.center,
        };
        self.hurt_animal(id, damage, source);
    }

    /// Ticks every animal's AI, breeding, grazing, egg laying, physics, natural
    /// spawning, and viewer synchronization.
    pub(super) fn tick_animals(&mut self) {
        if !self.animal_types.any_registered() {
            return;
        }
        self.maybe_spawn_natural_animal();

        // Snapshot living players and their main/off-hand items for tempting.
        let holders: Vec<([f64; 3], Option<String>, Option<String>)> = self
            .players
            .values()
            .filter(|p| !p.health.dead && p.game_mode != GameMode::Spectator)
            .map(|p| {
                (
                    p.position,
                    p.inventory.held_item().map(|s| s.item().to_owned()),
                    p.inventory
                        .get_slot(OFF_HAND_SLOT)
                        .map(|s| s.item().to_owned()),
                )
            })
            .collect();

        // Snapshot adult animals currently in love for same-species mate lookup.
        let in_love: Vec<(i32, AnimalKind, [f64; 3])> = self
            .animals
            .values()
            .filter(|a| a.is_alive() && !a.is_baby() && a.in_love_ticks > 0)
            .map(|a| (a.entity_id, a.kind, a.position))
            .collect();

        let ids: Vec<i32> = self.animals.keys().copied().collect();
        let mut to_remove = Vec::new();
        let mut breeds: Vec<(i32, i32, AnimalKind, [f64; 3], u8)> = Vec::new();
        let mut ambient: Vec<(AnimalKind, [f64; 3])> = Vec::new();
        let mut eggs: Vec<[f64; 3]> = Vec::new();
        let mut grazes: Vec<(i32, i32, i32, i32)> = Vec::new();
        // Those that moved, and from where.
        let mut stepped = Vec::new();

        let mut watched = BTreeMap::new();
        for eid in ids {
            let Some(mut animal) = self.animals.remove(&eid) else {
                continue;
            };
            let chunk = animal.chunk();
            if !self.is_watched(chunk, &mut watched) {
                self.animals.insert(eid, animal);
                continue;
            }
            self.entity_work.note_age(chunk);
            if let Some(left) = animal.dying_ticks {
                if left <= 1 {
                    to_remove.push(eid);
                    continue;
                }
                animal.dying_ticks = Some(left - 1);
                self.animals.insert(eid, animal);
                continue;
            }

            // Timers & baby growth.
            if animal.age < 0 {
                animal.age += 1;
                if animal.age == 0 {
                    animal.grew_up = true;
                    animal.meta_dirty = true;
                }
            }
            animal.protection.tick();
            animal.breed_cooldown = animal.breed_cooldown.saturating_sub(1);
            animal.panic_ticks = animal.panic_ticks.saturating_sub(1);
            if animal.in_love_ticks > 0 {
                animal.in_love_ticks -= 1;
            } else {
                animal.mate_ticks = 0;
            }
            if animal.ambient_ticks <= 1 {
                ambient.push((animal.kind, animal.position));
                animal.ambient_ticks = 160 + self.random.next_int() % 160;
            } else {
                animal.ambient_ticks -= 1;
            }

            // Adult chicken periodic egg laying.
            if animal.kind == AnimalKind::Chicken && !animal.is_baby() {
                if animal.egg_ticks <= 1 {
                    eggs.push(animal.position);
                    animal.egg_ticks =
                        EGG_LAY_MIN_TICKS + self.random.next_int() % EGG_LAY_RANGE_TICKS;
                } else {
                    animal.egg_ticks -= 1;
                }
            }

            // Sheared sheep grazes grass block underneath to regrow wool.
            if animal.kind == AnimalKind::Sheep && animal.sheared && animal.on_ground {
                if animal.graze_ticks <= 1 {
                    let gx = animal.position[0].floor() as i32;
                    let gy = (animal.position[1] - 0.1).floor() as i32;
                    let gz = animal.position[2].floor() as i32;
                    if self.is_grass_block(gx, gy, gz) {
                        animal.sheared = false;
                        animal.meta_dirty = true;
                        grazes.push((eid, gx, gy, gz));
                    }
                    animal.graze_ticks =
                        GRAZE_MIN_TICKS + self.random.next_int() % GRAZE_RANGE_TICKS;
                } else {
                    animal.graze_ticks -= 1;
                }
            }

            // Steering goal priority: panic > breeding > food tempt > wander.
            let mut desired_vel = [0.0f64; 2];
            if animal.panic_ticks > 0 {
                desired_vel = [
                    animal.panic_dir[0] * PANIC_SPEED,
                    animal.panic_dir[1] * PANIC_SPEED,
                ];
                animal.yaw = yaw_toward(animal.panic_dir[0], animal.panic_dir[1]);
                animal.pitch = 0.0;
            } else if let Some((mate_id, mate_pos)) = (!animal.is_baby()
                && animal.in_love_ticks > 0)
                .then(|| closest_mate(eid, animal.kind, animal.position, &in_love))
                .flatten()
            {
                let dx = mate_pos[0] - animal.position[0];
                let dz = mate_pos[2] - animal.position[2];
                let dist = (dx * dx + dz * dz).sqrt();
                animal.yaw = yaw_toward(dx, dz);
                animal.pitch = 0.0;
                if dist > BREED_MATE_RANGE {
                    desired_vel = [dx / dist * WALK_SPEED, dz / dist * WALK_SPEED];
                } else {
                    animal.mate_ticks += 1;
                    if animal.mate_ticks >= MATE_COMPLETE_TICKS && eid < mate_id {
                        breeds.push((
                            eid,
                            mate_id,
                            animal.kind,
                            [
                                (animal.position[0] + mate_pos[0]) * 0.5,
                                animal.position[1].max(mate_pos[1]),
                                (animal.position[2] + mate_pos[2]) * 0.5,
                            ],
                            animal.wool_color,
                        ));
                    }
                }
            } else if let Some(holder) =
                closest_food_holder(animal.kind, animal.position, &holders, TEMPT_RANGE)
            {
                let dx = holder[0] - animal.position[0];
                let dy = (holder[1] + 1.0) - (animal.position[1] + animal.bounds().1 * 0.75);
                let dz = holder[2] - animal.position[2];
                let horiz = (dx * dx + dz * dz).sqrt();
                animal.yaw = yaw_toward(dx, dz);
                animal.pitch = (-dy).atan2(horiz.max(0.01)).to_degrees() as f32;
                animal.wander_target = None;
                if horiz > TEMPT_STOP_RANGE {
                    desired_vel = [dx / horiz * TEMPT_SPEED, dz / horiz * TEMPT_SPEED];
                }
            } else {
                animal.pitch = 0.0;
                if let Some(target) = animal.wander_target {
                    let dx = target[0] - animal.position[0];
                    let dz = target[1] - animal.position[2];
                    let dist = (dx * dx + dz * dz).sqrt();
                    if dist < 0.35 {
                        animal.wander_target = None;
                        animal.idle_ticks = 40 + self.random.next_int() % 80;
                    } else {
                        animal.yaw = yaw_toward(dx, dz);
                        desired_vel = [dx / dist * WALK_SPEED, dz / dist * WALK_SPEED];
                    }
                } else if animal.idle_ticks > 0 {
                    animal.idle_ticks -= 1;
                } else {
                    let angle = self.random.next_double() * std::f64::consts::TAU;
                    let radius = 2.0 + self.random.next_double() * 5.0;
                    animal.wander_target = Some([
                        animal.position[0] + angle.cos() * radius,
                        animal.position[2] + angle.sin() * radius,
                    ]);
                }
            }

            if animal.on_ground
                && self.is_risky_way(animal.position, desired_vel, animal.body().shape, EASY_DROP)
            {
                desired_vel = [0.0; 2];
                animal.wander_target = None;
                // One that flees looks for another way.
                let [x, z] = animal.panic_dir;
                animal.panic_dir = [-z, x];
            }

            let before = animal.position;
            self.step_animal_physics(&mut animal, desired_vel);
            let next = animal.chunk();
            if !self.store.is_loaded(next) {
                // It waits at the edge until there is ground to step on.
                animal.position = before;
            } else if next != chunk {
                self.entity_work.note_crossing(eid, chunk, next);
            }
            stepped.push((eid, before));
            self.animals.insert(eid, animal);
        }

        self.harm_mobs(&stepped);

        // Complete same-species breeding pairs.
        for (a, b, kind, mid, color) in breeds {
            let both_ready = self.animals.get(&a).is_some_and(|c| c.in_love_ticks > 0)
                && self.animals.get(&b).is_some_and(|c| c.in_love_ticks > 0);
            if !both_ready {
                continue;
            }
            for parent in [a, b] {
                if let Some(c) = self.animals.get_mut(&parent) {
                    c.in_love_ticks = 0;
                    c.mate_ticks = 0;
                    c.breed_cooldown = BREED_COOLDOWN_TICKS;
                }
                self.broadcast_animal_event(parent, ENTITY_EVENT_LOVE_HEARTS);
            }
            let _ = self.spawn_animal(kind, mid, true, Some(color));
            let xp = 1 + (self.random.next_int() % 7);
            self.spawn_xp_orbs([mid[0], mid[1] + 0.5, mid[2]], xp);
        }

        for (eid, gx, gy, gz) in grazes {
            self.broadcast_animal_event(eid, ENTITY_EVENT_SHEEP_EAT);
            if let Ok(dirt) = self.source.tables.state("minecraft:dirt") {
                self.set_block((gx, gy, gz), dirt.id);
            }
        }
        for pos in eggs {
            self.play_animal_sound(pos, "minecraft:entity.chicken.egg", 1.0, 1.0);
            self.drop_item_stack("minecraft:egg", 1, [pos[0], pos[1] + 0.3, pos[2]]);
        }
        for (kind, pos) in ambient {
            self.play_animal_sound(pos, kind.ambient_sound(), ANIMAL_SOUND_VOLUME, 1.0);
        }
        for eid in to_remove {
            self.remove_animal_for_viewers(eid);
        }

        self.track_animals();
    }

    fn is_grass_block(&self, x: i32, y: i32, z: i32) -> bool {
        self.store
            .block(x, y, z)
            .and_then(|s| self.source.tables.state_name(s))
            .is_some_and(|n| n.starts_with("minecraft:grass_block"))
    }

    fn step_animal_physics(&mut self, animal: &mut Animal, way: [f64; 2]) {
        let (half_width, height) = animal.bounds();
        let legs = Legs {
            half_width,
            height,
            slowest_fall: (animal.kind == AnimalKind::Chicken).then_some(CHICKEN_FALL),
            climbs: false,
        };
        let before = animal.position;
        let mut stance = Stance {
            position: animal.position,
            velocity: animal.velocity,
            on_ground: animal.on_ground,
        };
        let knocked = animal.protection.is_knocked();
        if self.stride_in_world(&mut stance, legs, way, knocked) {
            animal.wander_target = None;
            animal.panic_dir = animal.panic_dir.map(|part| -part);
        }
        Stance {
            position: animal.position,
            velocity: animal.velocity,
            on_ground: animal.on_ground,
        } = stance;
        animal.moved |= animal.position != before;
    }

    fn is_solid_support(&self, x: i32, y: i32, z: i32) -> bool {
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
            .is_none_or(|name| !is_passable_block(name))
    }

    fn animal_can_stand_at(&self, x: i32, y: i32, z: i32) -> bool {
        !self.is_solid_support(x, y, z) && !self.is_solid_support(x, y + 1, z)
    }

    fn maybe_spawn_natural_animal(&mut self) {
        if self.tick == 0
            || !self.tick.is_multiple_of(NATURAL_SPAWN_INTERVAL)
            || self.animals.len() >= NATURAL_ANIMAL_CAP
            || self.players.is_empty()
        {
            return;
        }
        let Some(anchor) = self.players.values().next().map(|p| p.position) else {
            return;
        };
        let kind = AnimalKind::ALL[(self.random.next_int() as usize) % AnimalKind::ALL.len()];
        if self.animal_types.get(kind).is_none() {
            return;
        }
        let angle = self.random.next_double() * std::f64::consts::TAU;
        let dist = 16.0 + self.random.next_double() * 16.0;
        let x = (anchor[0] + angle.cos() * dist).floor() as i32;
        let z = (anchor[2] + angle.sin() * dist).floor() as i32;
        let base_y = anchor[1].floor() as i32;
        for y in (base_y - 8..=base_y + 8).rev() {
            if self.is_grass_block(x, y, z) && self.animal_can_stand_at(x, y + 1, z) {
                let _ = self.spawn_animal(
                    kind,
                    [f64::from(x) + 0.5, f64::from(y + 1), f64::from(z) + 0.5],
                    false,
                    None,
                );
                break;
            }
        }
    }

    fn drop_item_stack(&mut self, item: &str, count: u16, pos: [f64; 3]) {
        if count == 0 {
            return;
        }
        let max_stack = self.items.max_stack(item).unwrap_or(64);
        if let Ok(stack) = ItemStack::try_new(item, count, max_stack) {
            self.spawn_entity_drop(stack, pos);
        }
    }

    /// What a grown animal leaves; its meat is cooked if it was `burning`.
    fn drop_animal_loot(
        &mut self,
        kind: AnimalKind,
        wool_color: u8,
        sheared: bool,
        burning: bool,
        pos: [f64; 3],
    ) {
        let meat = |raw, cooked| if burning { cooked } else { raw };
        let drop_pos = [pos[0], pos[1] + 0.5, pos[2]];
        match kind {
            AnimalKind::Cow => {
                let leather = (self.random.next_int() % 3) as u16;
                let beef = 1 + (self.random.next_int() % 3) as u16;
                self.drop_item_stack("minecraft:leather", leather, drop_pos);
                let item = meat("minecraft:beef", "minecraft:cooked_beef");
                self.drop_item_stack(item, beef, drop_pos);
            }
            AnimalKind::Pig => {
                let pork = 1 + (self.random.next_int() % 3) as u16;
                let item = meat("minecraft:porkchop", "minecraft:cooked_porkchop");
                self.drop_item_stack(item, pork, drop_pos);
            }
            AnimalKind::Sheep => {
                let mutton = 1 + (self.random.next_int() % 2) as u16;
                let item = meat("minecraft:mutton", "minecraft:cooked_mutton");
                self.drop_item_stack(item, mutton, drop_pos);
                if !sheared {
                    let wool = wool_item_of(wool_color);
                    self.drop_item_stack(&wool, 1, drop_pos);
                }
            }
            AnimalKind::Chicken => {
                let feather = (self.random.next_int() % 3) as u16;
                self.drop_item_stack("minecraft:feather", feather, drop_pos);
                let item = meat("minecraft:chicken", "minecraft:cooked_chicken");
                self.drop_item_stack(item, 1, drop_pos);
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
        let types = self.animal_types;
        for animal in self.animals.values_mut() {
            let Some(entity_type) = types.get(animal.kind).and_then(|t| i32::try_from(t).ok())
            else {
                continue;
            };
            let chunk = chunk_of(animal.position[0], animal.position[2]);
            let spawn = animal_spawn_packets(animal, entity_type);
            let movement = animal
                .moved
                .then(|| animal_movement_packets(animal).map(Arc::new));
            let meta = animal
                .meta_dirty
                .then(|| Arc::new(animal_metadata_packet(animal)));
            animal.moved = false;
            animal.meta_dirty = false;
            animal.shown = animal.exposure;
            animal.grew_up = false;

            for viewer in self.players.values_mut() {
                let visible = viewer.view.has_sent(chunk);
                let known = viewer.seen.contains(&animal.entity_id);
                if visible && !known {
                    if let Some([add, data]) = &spawn {
                        viewer.handle.send(Outgoing::Packet(add.clone()));
                        viewer.handle.send(Outgoing::Packet(data.clone()));
                    }
                    viewer.seen.insert(animal.entity_id);
                } else if !visible && known {
                    viewer.seen.remove(&animal.entity_id);
                    viewer
                        .handle
                        .send(Outgoing::Packet(remove_entity(animal.entity_id)));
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

    fn remove_animal_for_viewers(&mut self, entity_id: i32) {
        let removed = Arc::new(remove_entity(entity_id));
        for viewer in self.players.values_mut() {
            if viewer.seen.remove(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&removed)));
            }
        }
    }

    fn broadcast_animal_event(&self, entity_id: i32, status: u8) {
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

    fn broadcast_animal_damage(&self, entity_id: i32, attacker_eid: i32, hurt_yaw: f32) {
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

    fn play_animal_sound(&mut self, pos: [f64; 3], sound: &str, volume: f32, pitch: f32) {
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

fn closest_food_holder(
    kind: AnimalKind,
    from: [f64; 3],
    holders: &[([f64; 3], Option<String>, Option<String>)],
    max_range: f64,
) -> Option<[f64; 3]> {
    let mut best = None;
    let mut best_sq = max_range * max_range;
    for (pos, main, off) in holders {
        let holds_food = main.as_deref().is_some_and(|i| kind.is_food(i))
            || off.as_deref().is_some_and(|i| kind.is_food(i));
        if !holds_food {
            continue;
        }
        let d2 =
            (pos[0] - from[0]).powi(2) + (pos[1] - from[1]).powi(2) + (pos[2] - from[2]).powi(2);
        if d2 <= best_sq {
            best_sq = d2;
            best = Some(*pos);
        }
    }
    best
}

fn closest_mate(
    self_id: i32,
    kind: AnimalKind,
    from: [f64; 3],
    in_love: &[(i32, AnimalKind, [f64; 3])],
) -> Option<(i32, [f64; 3])> {
    let mut best = None;
    let mut best_sq = BREED_SEARCH_RANGE * BREED_SEARCH_RANGE;
    for &(oid, okind, pos) in in_love {
        if oid == self_id || okind != kind {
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
