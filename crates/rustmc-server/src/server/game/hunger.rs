//! Survival hunger, saturation, exhaustion, natural healing and starving.
//!
//! Why: Survival play needs food drain from movement and actions, health
//! recovery funded by food and saturation, and difficulty-dependent starving
//! owned by the server rather than trusted from clients.
//!
//! Measured rules (official Java 26.3, docs/PROVENANCE.md):
//! - `serverbound::PLAYER_COMMAND` (packet 42) toggles sprinting with action
//!   `1` (`START_SPRINTING`) and `2` (`STOP_SPRINTING`). Sprinting is refused
//!   and cleared whenever `food <= 6` in Survival/Adventure.
//! - Exhaustion (capped at `40.0`, ignored in Creative/Spectator):
//!   - Sprinting on ground: `0.1 * round(horizontal_m * 100) * 0.01`.
//!   - Walking on ground: `0.0`.
//!   - Moving in water: `0.01 * round(dist_m * 100) * 0.01`.
//!   - Jumping (`prev_on_ground && !on_ground && dy > 0`): `0.05` normal,
//!     `0.20` while sprinting (airborne steps add no horizontal sprint cost).
//!   - Breaking a block in Survival: `0.005` (including zero-hardness blocks).
//!   - Natural healing: `min(saturation, 6.0)` for fast heal, `6.0` for slow.
//!   - Fall damage: `0.0` (verified live on official 26.3).
//! - Each tick:
//!   - If `exhaustion > 4.0`, subtract `4.0` once; decrement `saturation` by
//!     `1.0` (floored at `0.0`), else if not Peaceful decrement `food` by `1`.
//!   - Fast heal (`food == 20 && saturation > 0.0 && health < 20.0`): every 10
//!     ticks heal `min(saturation, 6.0) / 6.0` and add `min(saturation, 6.0)`
//!     exhaustion.
//!   - Slow heal (`food >= 18 && health < 20.0`): every 80 ticks heal `1.0`
//!     and add `6.0` exhaustion.
//!   - Starving (`food == 0`): every 80 ticks deal `1.0` damage (`Cause::Starve`)
//!     if `health > 10.0` (Easy), `health > 1.0` (Normal), or always (Hard);
//!     never on Peaceful.
//!   - Peaceful passive recovery: every 20 ticks `+1.0` health and `+1.0`
//!     saturation (up to `food`); every 10 ticks `+1` food (up to 20).
//!
//! Done: full exhaustion accounting for movement, jumping, swimming and block
//! breaking, fast/slow healing, starving by difficulty, Peaceful recovery,
//! `PLAYER_COMMAND` sprinting, `CHANGE_DIFFICULTY` (packet 10), `/difficulty`,
//! `server.properties` `difficulty`, and `player.dat` persistence.
//!
//! Not done: combat attack/damage exhaustion (no melee combat yet),
//! `natural_health_regeneration` gamerule toggle, and Hunger/Saturation status
//! effects.
//!
//! Sources: direct measurements on the official Java 26.3 server
//! (docs/PROVENANCE.md); minecraft.wiki `Hunger`, `Difficulty`,
//! `Java Edition protocol/Packets` (`Change Difficulty`, `Player Command`,
//! `Set Health`).

use super::Game;
use super::health::{Cause, Health, REGENERATION_FOOD, takes_damage};
use crate::chunk_adapter::StateKind;
use crate::java_packets::play::clientbound;
use crate::java_wire::read_varint;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::storage::players::{FULL_FOOD, FULL_HEALTH};

/// Upper bound on accumulated exhaustion (vanilla `40.0`).
pub const MAX_EXHAUSTION: f32 = 40.0;
/// Exhaustion above which one point of saturation or food is spent.
pub const EXHAUSTION_THRESHOLD: f32 = 4.0;
/// Exhaustion per metre sprinted on the ground.
pub const EXHAUSTION_SPRINT_PER_BLOCK: f32 = 0.1;
/// Exhaustion per metre moved while in water.
pub const EXHAUSTION_SWIM_PER_BLOCK: f32 = 0.01;
/// Exhaustion for a non-sprinting jump.
pub const EXHAUSTION_JUMP: f32 = 0.05;
/// Exhaustion for a sprinting jump.
pub const EXHAUSTION_SPRINT_JUMP: f32 = 0.2;
/// Exhaustion for breaking a block in Survival.
pub const EXHAUSTION_BREAK_BLOCK: f32 = 0.005;
/// Exhaustion per slow-regeneration point (food 18..20 without saturation).
pub const EXHAUSTION_SLOW_HEAL: f32 = 6.0;
/// Maximum saturation burst converted in one fast-heal step.
pub const MAX_FAST_HEAL_BOOST: f32 = 6.0;
/// Ticks between fast-heal steps (food == 20 and saturation > 0).
pub const FAST_HEAL_TICKS: u32 = 10;
/// Ticks between slow-heal steps (food >= 18).
pub const SLOW_HEAL_TICKS: u32 = 80;
/// Ticks between starvation damage steps (food == 0).
pub const STARVE_TICKS: u32 = 80;
/// Health floor below which Easy starvation does not deal damage.
pub const EASY_STARVE_FLOOR: f32 = 10.0;
/// Health floor below which Normal starvation does not deal damage.
pub const NORMAL_STARVE_FLOOR: f32 = 1.0;
/// Minimum food required to sprint in Survival/Adventure (`food > 6`).
pub const MIN_SPRINT_FOOD: u32 = 7;

/// `serverbound::PLAYER_COMMAND` (42) action IDs measured on Java 26.3.
pub const ACTION_START_SPRINTING: u32 = 1;
pub const ACTION_STOP_SPRINTING: u32 = 2;

/// World difficulty levels (vanilla `server.properties` and protocol IDs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Difficulty {
    Peaceful = 0,
    #[default]
    Easy = 1,
    Normal = 2,
    Hard = 3,
}

impl Difficulty {
    /// Numeric protocol and `server.properties` ID (`0..=3`).
    pub const fn id(self) -> u8 {
        self as u8
    }

    /// Lowercase canonical name used in commands and configuration.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Peaceful => "peaceful",
            Self::Easy => "easy",
            Self::Normal => "normal",
            Self::Hard => "hard",
        }
    }

    /// Title-cased display name used in vanilla `/difficulty` replies.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Peaceful => "Peaceful",
            Self::Easy => "Easy",
            Self::Normal => "Normal",
            Self::Hard => "Hard",
        }
    }

    /// Parses a difficulty name or numeric ID (`0..=3`), case-insensitively.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "peaceful" | "0" => Some(Self::Peaceful),
            "easy" | "1" => Some(Self::Easy),
            "normal" | "2" => Some(Self::Normal),
            "hard" | "3" => Some(Self::Hard),
            _ => None,
        }
    }
}

/// Clientbound `Change Difficulty` (packet 10): `difficulty: u8, locked: bool`.
pub fn change_difficulty_packet(difficulty: Difficulty, locked: bool) -> Packet {
    Packet {
        id: clientbound::CHANGE_DIFFICULTY,
        body: vec![difficulty.id(), u8::from(locked)],
    }
}

/// Result of one server tick of hunger/regeneration/starvation on a player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HungerTick {
    /// Whether `Set Health` should be sent because health/food/saturation changed.
    pub send_health: bool,
    /// Starvation damage to apply this tick, if any.
    pub starve_damage: Option<f32>,
}

impl Health {
    /// Adds exhaustion to a player, clamped to [`MAX_EXHAUSTION`].
    pub fn add_exhaustion(&mut self, amount: f32) {
        if amount > 0.0 && amount.is_finite() {
            self.exhaustion = (self.exhaustion + amount).min(MAX_EXHAUSTION);
        }
    }

    /// Records movement exhaustion for one accepted movement packet.
    pub fn record_movement(
        &mut self,
        from: [f64; 3],
        to: [f64; 3],
        prev_on_ground: bool,
        on_ground: bool,
        sprinting: bool,
        in_water: bool,
    ) {
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let dz = to[2] - from[2];

        // Jump detected on leaving ground with upward movement.
        if prev_on_ground && !on_ground && dy > 0.0 {
            self.add_exhaustion(if sprinting {
                EXHAUSTION_SPRINT_JUMP
            } else {
                EXHAUSTION_JUMP
            });
        }

        if in_water {
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let cm = (dist * 100.0).round() as u32;
            if cm > 0 {
                self.add_exhaustion(EXHAUSTION_SWIM_PER_BLOCK * (cm as f32) * 0.01);
            }
        } else if on_ground && sprinting {
            let horiz = (dx * dx + dz * dz).sqrt();
            let cm = (horiz * 100.0).round() as u32;
            if cm > 0 {
                self.add_exhaustion(EXHAUSTION_SPRINT_PER_BLOCK * (cm as f32) * 0.01);
            }
        }
    }

    /// Advances hunger, natural healing, starvation, and Peaceful passive
    /// recovery by one server tick.
    pub fn tick_hunger(&mut self, difficulty: Difficulty, can_take_damage: bool) -> HungerTick {
        if self.dead {
            return HungerTick {
                send_health: false,
                starve_damage: None,
            };
        }

        let mut starve_damage = None;

        // 1. Drain accumulated exhaustion (at most one step per tick, strictly > 4.0).
        if self.exhaustion > EXHAUSTION_THRESHOLD {
            self.exhaustion -= EXHAUSTION_THRESHOLD;
            if self.saturation > 0.0 {
                self.saturation = (self.saturation - 1.0).max(0.0);
            } else if difficulty != Difficulty::Peaceful {
                self.food = self.food.saturating_sub(1);
            }
        }

        // 2. Regeneration and starvation.
        let hurt = self.health > 0.0 && self.health < FULL_HEALTH;
        if self.food >= FULL_FOOD && self.saturation > 0.0 && hurt {
            self.food_tick_timer += 1;
            if self.food_tick_timer >= FAST_HEAL_TICKS {
                let boost = self.saturation.min(MAX_FAST_HEAL_BOOST);
                self.health = (self.health + boost / MAX_FAST_HEAL_BOOST).min(FULL_HEALTH);
                if can_take_damage {
                    self.add_exhaustion(boost);
                }
                self.food_tick_timer = 0;
            }
        } else if self.food >= REGENERATION_FOOD && hurt {
            self.food_tick_timer += 1;
            if self.food_tick_timer >= SLOW_HEAL_TICKS {
                self.health = (self.health + 1.0).min(FULL_HEALTH);
                if can_take_damage {
                    self.add_exhaustion(EXHAUSTION_SLOW_HEAL);
                }
                self.food_tick_timer = 0;
            }
        } else if self.food == 0 {
            self.food_tick_timer += 1;
            if self.food_tick_timer >= STARVE_TICKS {
                let allowed = match difficulty {
                    Difficulty::Peaceful => false,
                    Difficulty::Easy => self.health > EASY_STARVE_FLOOR,
                    Difficulty::Normal => self.health > NORMAL_STARVE_FLOOR,
                    Difficulty::Hard => true,
                };
                if can_take_damage && allowed {
                    starve_damage = Some(1.0);
                }
                self.food_tick_timer = 0;
            }
        } else {
            self.food_tick_timer = 0;
        }

        // 3. Peaceful passive recovery: vanilla checks the player's lifetime
        // tick counter (`tick_count % 20 == 0` for health/saturation and
        // `tick_count % 10 == 0` for food), so advance the counter every tick.
        self.peaceful_tick = self.peaceful_tick.wrapping_add(1);
        if difficulty == Difficulty::Peaceful {
            if self.peaceful_tick.is_multiple_of(20) && self.health < FULL_HEALTH {
                self.health = (self.health + 1.0).min(FULL_HEALTH);
            }
            if self.peaceful_tick.is_multiple_of(10) && self.food < FULL_FOOD {
                self.food += 1;
            }
            if self.peaceful_tick.is_multiple_of(20) && self.saturation < self.food as f32 {
                self.saturation = (self.saturation + 1.0).min(self.food as f32);
            }
        }

        let send_health = self.needs_health_sync() && starve_damage.is_none();
        HungerTick {
            send_health,
            starve_damage,
        }
    }
}

impl Game {
    /// Sends the current world difficulty to one player.
    pub(super) fn send_difficulty(&self, id: ConnectionId) {
        if let Some(player) = self.players.get(&id) {
            player
                .handle
                .send(Outgoing::Packet(change_difficulty_packet(
                    self.difficulty,
                    false,
                )));
        }
    }

    /// Updates the world difficulty and notifies every connected player.
    pub(super) fn set_difficulty(&mut self, difficulty: Difficulty) {
        self.difficulty = difficulty;
        self.broadcast(change_difficulty_packet(difficulty, false));
    }

    /// Handles `serverbound::PLAYER_COMMAND` (packet 42: start/stop sprinting).
    pub(super) fn player_command(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let (_, n1) = read_varint(body)
            .ok()
            .flatten()
            .ok_or(super::reason::BAD_PACKET)?;
        let (action, n2) = read_varint(&body[n1..])
            .ok()
            .flatten()
            .ok_or(super::reason::BAD_PACKET)?;
        let (_, n3) = read_varint(&body[n1 + n2..])
            .ok()
            .flatten()
            .ok_or(super::reason::BAD_PACKET)?;
        if n1 + n2 + n3 != body.len() {
            return Err(super::reason::BAD_PACKET);
        }
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        match action {
            ACTION_START_SPRINTING => {
                let can_sprint =
                    !takes_damage(player.game_mode) || player.health.food >= MIN_SPRINT_FOOD;
                player.sprinting = can_sprint;
            }
            ACTION_STOP_SPRINTING => {
                player.sprinting = false;
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether the block at the player's feet is water.
    fn player_in_water(&self, position: [f64; 3]) -> bool {
        let bx = position[0].floor() as i32;
        let by = position[1].floor() as i32;
        let bz = position[2].floor() as i32;
        let Some(state) = self.store.block(bx, by, bz) else {
            return false;
        };
        self.source.tables.kind(state) == Some(StateKind::Fluid)
            && self
                .source
                .tables
                .state_name(state)
                .is_some_and(|name| name.starts_with("minecraft:water"))
    }

    /// Applies movement-based hunger exhaustion after an accepted move packet.
    pub(super) fn after_move_hunger(
        &mut self,
        id: ConnectionId,
        from: [f64; 3],
        to: [f64; 3],
        prev_on_ground: bool,
        on_ground: bool,
    ) {
        let in_water = self.player_in_water(to);
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if !takes_damage(player.game_mode) || player.health.dead {
            return;
        }
        if player.health.food < MIN_SPRINT_FOOD {
            player.sprinting = false;
        }
        let sprinting = player.sprinting;
        player
            .health
            .record_movement(from, to, prev_on_ground, on_ground, sprinting, in_water);
    }

    /// Adds Survival block-breaking exhaustion (`0.005`).
    pub(super) fn add_break_exhaustion(&mut self, id: ConnectionId) {
        if let Some(player) = self.players.get_mut(&id)
            && takes_damage(player.game_mode)
            && !player.health.dead
        {
            player.health.add_exhaustion(EXHAUSTION_BREAK_BLOCK);
        }
    }

    /// Applies starvation damage via `Game::damage`.
    pub(super) fn apply_starve_damage(&mut self, id: ConnectionId, amount: f32) {
        self.damage(id, amount, Cause::Starve);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprint_jump_swim_and_break_exhaustion_match_official_26_3() {
        let mut h = Health::default();
        // Walking on ground: 0 exhaustion
        h.record_movement([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], true, true, false, false);
        assert_eq!(h.exhaustion, 0.0);

        // Sprinting 10m on ground: 1.0 exhaustion
        h.record_movement([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], true, true, true, false);
        assert!((h.exhaustion - 1.0).abs() < 1e-5);

        // Normal jump: +0.05
        h.record_movement([0.0, 0.0, 0.0], [0.3, 0.42, 0.0], true, false, false, false);
        assert!((h.exhaustion - 1.05).abs() < 1e-5);

        // Sprint jump: +0.20 (no horizontal sprint cost while airborne)
        h.record_movement([0.0, 0.0, 0.0], [0.3, 0.42, 0.0], true, false, true, false);
        assert!((h.exhaustion - 1.25).abs() < 1e-5);

        // Swimming 2m: +0.02
        h.record_movement([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], false, false, false, true);
        assert!((h.exhaustion - 1.27).abs() < 1e-5);

        // Breaking a block: +0.005
        h.add_exhaustion(EXHAUSTION_BREAK_BLOCK);
        assert!((h.exhaustion - 1.275).abs() < 1e-5);
    }

    #[test]
    fn fast_heal_matches_official_26_3_sequence() {
        // Matches live measurement on official 26.3:
        // food=20, sat=6.0, exh=0.08, hp=18.0 -> +10t hp=19.0 sat=5.0 exh=2.08
        // -> +20t hp=19.833334 sat=4.0 exh=3.08 -> +30t hp=20.0 sat=3.0 exh=3.08
        let mut h = Health::default();
        h.health = 18.0;
        h.saturation = 6.0;
        h.exhaustion = 0.08;

        for _ in 0..10 {
            h.tick_hunger(Difficulty::Normal, true);
        }
        // Exhaustion 0.08 + 6.0 = 6.08 drains on the next tick.
        h.tick_hunger(Difficulty::Normal, true);
        assert!((h.health - 19.0).abs() < 1e-5);
        assert!((h.saturation - 5.0).abs() < 1e-5);
        assert!((h.exhaustion - 2.08).abs() < 1e-5);

        for _ in 0..9 {
            h.tick_hunger(Difficulty::Normal, true);
        }
        h.tick_hunger(Difficulty::Normal, true);
        assert!((h.health - (19.0 + 5.0 / 6.0)).abs() < 1e-5);
        assert!((h.saturation - 4.0).abs() < 1e-5);
        assert!((h.exhaustion - 3.08).abs() < 1e-5);

        for _ in 0..9 {
            h.tick_hunger(Difficulty::Normal, true);
        }
        h.tick_hunger(Difficulty::Normal, true);
        assert!((h.health - 20.0).abs() < 1e-5);
        assert!((h.saturation - 3.0).abs() < 1e-5);
        assert!((h.exhaustion - 3.08).abs() < 1e-5);
    }

    #[test]
    fn slow_heal_and_starvation_floors_by_difficulty() {
        // Slow heal: food=19, sat=0, hp=16 -> 80 ticks -> hp=17, +6 exhaustion
        let mut h = Health::default();
        h.health = 16.0;
        h.food = 19;
        h.saturation = 0.0;
        for _ in 0..80 {
            h.tick_hunger(Difficulty::Normal, true);
        }
        assert_eq!(h.health, 17.0);
        assert!((h.exhaustion - 6.0).abs() < 1e-5);
        // Next tick drains 4.0 exhaustion -> food drops to 18, exhaustion=2.0
        let out = h.tick_hunger(Difficulty::Normal, true);
        assert!(out.send_health);
        assert_eq!(h.food, 18);
        assert!((h.exhaustion - 2.0).abs() < 1e-5);

        // Starving: Easy stops at 10.0, Normal stops at 1.0, Hard kills at 0.0
        for (diff, start_hp, expect_hit) in [
            (Difficulty::Peaceful, 20.0, false),
            (Difficulty::Easy, 11.0, true),
            (Difficulty::Easy, 10.0, false),
            (Difficulty::Normal, 2.0, true),
            (Difficulty::Normal, 1.0, false),
            (Difficulty::Hard, 1.0, true),
        ] {
            let mut s = Health::default();
            s.food = 0;
            s.saturation = 0.0;
            s.health = start_hp;
            let mut hit = false;
            for _ in 0..80 {
                if s.tick_hunger(diff, true).starve_damage.is_some() {
                    hit = true;
                }
            }
            assert_eq!(hit, expect_hit, "difficulty={diff:?} start_hp={start_hp}");
        }
    }

    #[test]
    fn peaceful_recovers_food_saturation_and_health() {
        let mut h = Health::default();
        h.health = 1.0;
        h.food = 0;
        h.saturation = 0.0;
        for _ in 0..20 {
            h.tick_hunger(Difficulty::Peaceful, true);
        }
        assert_eq!(h.health, 2.0);
        assert_eq!(h.food, 2);
        assert_eq!(h.saturation, 1.0);
    }
}
