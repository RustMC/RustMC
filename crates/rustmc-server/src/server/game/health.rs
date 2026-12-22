//! Health: fall and void damage, natural regeneration, death and respawn.
//!
//! Why: Survival needs danger and its consequence; the server owns health
//! so a client cannot ignore damage.
//! Done: health, food and saturation sent with Set Health under vanilla's
//! change rule; fall damage of one point per block fallen beyond three in
//! Survival and Adventure; void damage below the world; fast and slow natural
//! regeneration and difficulty-dependent starving (in `hunger`); death with
//! the respawn screen, a death message to everyone and the inventory dropped;
//! respawn at the world spawn with full health; persistence in `player.dat`.
//! TODO: translated death messages (the English text is sent). Damage by mobs
//! and players is in `combat`; lava, fire, water and harmful blocks in `harm`.
//!
//! Sources: minecraft.wiki `Health`, `Damage` (fall damage: distance fallen
//! minus the 3-block safe fall distance), `Void` (4 damage every 10 ticks
//! below 64 blocks under the world), `Hunger` (natural regeneration),
//! `Java Edition protocol/Packets` (Set Health, Combat Death, Respawn,
//! Client Status).

use std::sync::Arc;

use super::Game;
use super::chat::system_message;
use super::harm::{Body, Hazard, WalkingSpeed};
use crate::chunk_adapter::OVERWORLD_MIN_Y as MIN_Y;
use crate::java_packets::play::clientbound;
use crate::java_wire::{put_nbt_text, put_varint, read_varint};
use crate::net::framing::Packet;
use crate::protocol::entity_spawn::RemoveEntitiesPacket;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::{
    GameMode, abilities, chunk_cache_center, default_spawn, respawn, set_time, teleport,
    wait_for_chunks,
};
use crate::server::world::view::{View, chunk_of};
use crate::storage::players::{
    FULL_AIR, FULL_FOOD, FULL_HEALTH, NOT_BURNING, PlayerData, START_SATURATION,
};

/// Blocks a player can fall without damage.
pub const SAFE_FALL_DISTANCE: f64 = 3.0;
/// Food from which health regenerates.
pub const REGENERATION_FOOD: u32 = 18;
/// How far below the lowest block the void starts hurting.
pub const VOID_DEPTH: f64 = 64.0;
/// Void damage and how often it repeats.
pub const VOID_DAMAGE: f32 = 4.0;
pub const VOID_INTERVAL_TICKS: u64 = 10;
/// Client Status action: respawn after death.
pub const ACTION_RESPAWN: u32 = 0;

/// What killed a player, for the death message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// Something that is not a creature.
    World(Hazard),
    Mob(&'static str),
    Arrow(&'static str),
    Explosion(&'static str),
    Player(String),
}

impl Cause {
    /// Vanilla's English death message.
    fn message(&self, name: &str) -> String {
        match self {
            Self::World(hazard) => hazard.message(name),
            Self::Mob(mob) => format!("{name} was slain by {mob}"),
            Self::Arrow(mob) => format!("{name} was shot by {mob}"),
            Self::Explosion(mob) => format!("{name} was blown up by {mob}"),
            Self::Player(other) => format!("{name} was slain by {other}"),
        }
    }
}

/// A player's health and hunger state.
#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    pub health: f32,
    pub food: u32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub food_tick_timer: u32,
    pub(super) peaceful_tick: u32,
    /// Last values sent to the client in `Set Health` (vanilla sends an update
    /// only when health, food, or whether saturation is zero changes).
    last_sent_health: f32,
    last_sent_food: u32,
    last_sent_sat_zero: bool,
    /// Highest point of the current fall, while airborne.
    fall_peak: Option<f64>,
    pub dead: bool,
    /// Ticks of breath left; below 0 while drowning.
    pub air: i32,
    /// Ticks left burning when above 0.
    pub fire: i32,
    /// Ticks spent in powder snow, up to `FULLY_FROZEN`.
    pub frozen: i32,
    /// The room the player took up last tick.
    pub(super) body: Body,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            health: FULL_HEALTH,
            food: FULL_FOOD,
            saturation: START_SATURATION,
            exhaustion: 0.0,
            food_tick_timer: 0,
            peaceful_tick: 0,
            last_sent_health: -1.0,
            last_sent_food: u32::MAX,
            last_sent_sat_zero: true,
            fall_peak: None,
            dead: false,
            air: FULL_AIR,
            fire: NOT_BURNING,
            frozen: 0,
            body: Body::Standing,
        }
    }
}

impl Health {
    /// Tracks a move; returns the fall damage of a landing, if any.
    pub fn moved(&mut self, y: f64, on_ground: bool, takes_damage: bool) -> Option<f32> {
        if !takes_damage {
            self.fall_peak = None;
            return None;
        }
        if !on_ground {
            self.fall_peak = Some(self.fall_peak.map_or(y, |peak| peak.max(y)));
            return None;
        }
        let distance = self.fall_peak.take()? - y;
        let damage = (distance - SAFE_FALL_DISTANCE).ceil();
        (damage > 0.0).then_some(damage as f32)
    }

    /// The state a returning player left with, standing at height `y`.
    pub fn restored(saved: &PlayerData, y: f64) -> Self {
        Self {
            health: saved.health,
            food: saved.food,
            saturation: saved.saturation,
            exhaustion: saved.exhaustion,
            food_tick_timer: saved.food_tick_timer,
            peaceful_tick: 0,
            last_sent_health: -1.0,
            last_sent_food: u32::MAX,
            last_sent_sat_zero: true,
            fall_peak: (saved.fall_distance > 0.0).then_some(y + saved.fall_distance),
            dead: saved.health <= 0.0,
            air: saved.air,
            fire: saved.fire,
            frozen: saved.frozen,
            body: Body::Standing,
        }
    }

    /// Whether `Set Health` needs to be sent under vanilla's change rule
    /// (health changed, food changed, or saturation crossed zero).
    pub(super) fn needs_health_sync(&self) -> bool {
        self.health != self.last_sent_health
            || self.food != self.last_sent_food
            || (self.saturation == 0.0) != self.last_sent_sat_zero
    }

    /// Builds `Set Health` and records the sent snapshot.
    pub(super) fn sync_packet(&mut self) -> Packet {
        self.last_sent_health = self.health;
        self.last_sent_food = self.food;
        self.last_sent_sat_zero = self.saturation == 0.0;
        self.packet()
    }

    /// Blocks fallen so far, at height `y`.
    pub fn fall_distance(&self, y: f64) -> f64 {
        self.fall_peak.map_or(0.0, |peak| (peak - y).max(0.0))
    }

    /// Forgets the current fall, as a teleport does.
    pub fn reset_fall(&mut self) {
        self.fall_peak = None;
    }

    fn packet(&self) -> Packet {
        let mut body = self.health.max(0.0).to_be_bytes().to_vec();
        put_varint(self.food, &mut body);
        body.extend(self.saturation.to_be_bytes());
        Packet {
            id: clientbound::SET_HEALTH,
            body,
        }
    }
}

/// Whether a game mode takes damage.
pub fn takes_damage(mode: GameMode) -> bool {
    matches!(mode, GameMode::Survival | GameMode::Adventure)
}

impl Game {
    /// Sends a player their health.
    pub(super) fn send_health(&mut self, id: ConnectionId) {
        if let Some(player) = self.players.get_mut(&id) {
            let pkt = player.health.sync_packet();
            player.handle.send(Outgoing::Packet(pkt));
        }
    }

    /// Applies fall damage after a move.
    pub(super) fn after_move(&mut self, id: ConnectionId, y: f64, on_ground: bool) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let damage = player
            .health
            .moved(y, on_ground, takes_damage(player.game_mode));
        if let Some(damage) = damage {
            self.hurt_by_world(id, damage, Hazard::Fall);
        }
    }

    /// Takes health from a player; at zero they die.
    pub(super) fn damage(&mut self, id: ConnectionId, amount: f32, cause: Cause) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if player.health.dead {
            return;
        }
        player.health.health -= amount;
        let pkt = player.health.sync_packet();
        player.handle.send(Outgoing::Packet(pkt));
        if player.health.health <= 0.0 {
            self.die(id, cause);
        }
    }

    fn die(&mut self, id: ConnectionId, cause: Cause) {
        if !self.close_open_window(id, true) {
            self.put_held_back(id);
        }
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.health.dead = true;
        player.consuming = None;
        player.health.reset_fall();
        let message = cause.message(&player.profile.name);
        let mut kill = Vec::new();
        put_varint(player.entity_id as u32, &mut kill);
        if put_nbt_text(&message, &mut kill).is_ok() {
            player.handle.send(Outgoing::Packet(Packet {
                id: clientbound::PLAYER_COMBAT_KILL,
                body: kill,
            }));
        }
        // Everything carried (inventory, cursor, and 2x2 crafting grid — never
        // the virtual crafting output preview) drops where the player died.
        let before = player.slots();
        let held = std::mem::take(&mut player.held);
        let carried: Vec<_> = before
            .iter()
            .cloned()
            .chain(held.grid)
            .chain([held.cursor])
            .flatten()
            .collect();
        player.inventory = crate::world::inventory::PlayerInventory::new();
        player.recorded.forget_revision();
        player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
        let at = player.position;
        let entity_id = player.entity_id;
        let drop_xp = player.xp.death_drop_xp();
        player.xp.reset();
        player.handle.send(Outgoing::Packet(player.xp.packet()));
        self.send_inventory(id);
        if drop_xp > 0 {
            self.spawn_xp_orbs([at[0], at[1] + 0.5, at[2]], drop_xp);
        }
        for stack in carried {
            self.spawn_item(
                stack,
                (
                    at[0].floor() as i32,
                    at[1].floor() as i32,
                    at[2].floor() as i32,
                ),
            );
        }
        let mut body = Vec::new();
        RemoveEntitiesPacket::single(entity_id).encode_payload(&mut body);
        let removed = Arc::new(Packet {
            id: clientbound::REMOVE_ENTITIES,
            body,
        });
        for viewer in self.players.values_mut() {
            if viewer.seen.remove(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&removed)));
            }
        }
        if let Some(packet) = system_message(&message) {
            self.tell_all(packet);
        }
        crate::server::log::event("player_died", &[("message", &message)]);
    }

    /// Client Status from a player.
    pub(super) fn client_command(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let (action, n) = read_varint(body)
            .ok()
            .flatten()
            .ok_or(super::reason::BAD_PACKET)?;
        if n != body.len() {
            return Err(super::reason::BAD_PACKET);
        }
        if action == ACTION_RESPAWN {
            self.respawn_player(id);
        }
        Ok(())
    }

    /// Brings a dead player back at the world spawn.
    fn respawn_player(&mut self, id: ConnectionId) {
        // Looked at first: a client can ask for this at any time, and finding
        // a place is not for free.
        let Some(mode) = self
            .players
            .get(&id)
            .filter(|player| player.health.dead)
            .map(|player| player.game_mode)
        else {
            return;
        };
        let spawn = self.arrival(mode);
        let compass = self.compass_target();
        let tick = self.tick;
        let day_time = self.day_time;
        let sea_level = self.store.sea_level();
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.health = super::health::Health::default();
        player.flying = false;
        // Official 26.3 forgets the sneaking key until the client reports it.
        player.sneaking = false;
        player.pose = super::appearance::POSE_STANDING;
        player.walking_speed = WalkingSpeed::default();
        let Ok(packet) = respawn(player.game_mode, sea_level, &self.manifest) else {
            return;
        };
        player.next_teleport_id = player.next_teleport_id.wrapping_add(1);
        let teleport_id = player.next_teleport_id;
        player.awaiting_teleport = Some(teleport_id);
        player.position = spawn;
        player.moved = true;
        // The client forgets its world on respawn: chunks and entities are
        // sent again.
        let center = chunk_of(spawn[0], spawn[2]);
        player.view = View::new(center, player.view.distance());
        player.seen.clear();
        let health_pkt = player.health.sync_packet();
        let mut packets = vec![packet, abilities(player.game_mode, false), health_pkt];
        if let Ok(time) = set_time(tick, day_time, &self.manifest) {
            packets.push(time);
        }
        packets.push(default_spawn(compass));
        packets.push(chunk_cache_center(center.0, center.1));
        packets.push(wait_for_chunks());
        packets.push(teleport(teleport_id, spawn, player.yaw, player.pitch));
        for packet in packets {
            player.handle.send(Outgoing::Packet(packet));
        }
        self.send_own_entity_data(id);
        // Respawn resets the client's inventory.
        self.send_inventory(id);
        self.send_experience(id);
    }

    /// Per-tick health and hunger: exhaustion, regeneration, starvation and the void.
    pub(super) fn tick_health(&mut self) {
        let void = f64::from(MIN_Y) - VOID_DEPTH;
        let difficulty = self.difficulty;
        let mut void_hurt = Vec::new();
        let mut starve_hurt = Vec::new();
        for (id, player) in &mut self.players {
            player.hurt_ticks = player.hurt_ticks.saturating_sub(1);
            if player.health.dead {
                continue;
            }
            let can_damage = takes_damage(player.game_mode);
            if can_damage
                && player.position[1] < void
                && self.tick.is_multiple_of(VOID_INTERVAL_TICKS)
            {
                void_hurt.push(*id);
            }
            let outcome = player.health.tick_hunger(difficulty, can_damage);
            if can_damage && player.health.food < super::hunger::MIN_SPRINT_FOOD {
                player.sprinting = false;
            }
            if outcome.send_health {
                let pkt = player.health.sync_packet();
                player.handle.send(Outgoing::Packet(pkt));
            }
            if let Some(amount) = outcome.starve_damage {
                starve_hurt.push((*id, amount));
            }
        }
        for id in void_hurt {
            self.hurt_by_world(id, VOID_DAMAGE, Hazard::Void);
        }
        for (id, amount) in starve_hurt {
            self.apply_starve_damage(id, amount);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_beyond_three_blocks_hurt_one_point_per_block() {
        let mut health = Health::default();
        assert_eq!(health.moved(80.0, false, true), None);
        assert_eq!(health.moved(78.0, false, true), None);
        assert_eq!(
            health.moved(70.0, true, true),
            Some(7.0),
            "10 blocks: 7 damage"
        );
        assert_eq!(health.moved(70.0, false, true), None);
        assert_eq!(health.moved(67.0, true, true), None, "3 blocks are safe");
        assert_eq!(health.moved(80.0, false, false), None);
        assert_eq!(
            health.moved(60.0, true, false),
            None,
            "no damage in Creative"
        );
    }

    #[test]
    fn set_health_carries_health_food_and_saturation() {
        let packet = Health::default().packet();
        assert_eq!(packet.id, clientbound::SET_HEALTH);
        assert_eq!(packet.body[..4], FULL_HEALTH.to_be_bytes());
        assert_eq!(packet.body[4], 20);
        assert_eq!(packet.body[5..], START_SATURATION.to_be_bytes());
    }
}
