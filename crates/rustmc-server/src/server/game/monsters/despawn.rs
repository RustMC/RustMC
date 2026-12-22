//! Monsters going away when players leave them behind.
//!
//! Why: without it, every monster that ever appeared stays in the world, and
//! a much explored world fills up with them.
//!
//! Measured on the official Java 26.3 server
//! (docs/provenance/animals-and-monsters.md), with the distance from a monster
//! to the nearest player who is not a spectator:
//! - beyond 128 blocks it goes at once;
//! - after 600 ticks with no player within 32 blocks and no hit, it goes with
//!   a chance of 1 in 800 each tick while it is farther than 32 blocks;
//! - one with `PersistenceRequired` stays, as a name tag makes it; a name
//!   alone does not keep it.
//!
//! With only spectators, nothing goes.
//!
//! Done: all of the above, for every kind of monster.
//! TODO: the official server counts the 600 ticks faster for a monster in
//! bright light (not measured); monsters riding something or holding an item
//! they picked up stay there, which RustMC has no use for yet.
//!
//! Sources: measurements on the official Java 26.3 server.

use super::Monster;
use crate::server::game::Game;
use crate::server::join::GameMode;
use crate::storage::nbt::Tag;

/// Farther than this from every player, a monster goes at once.
const GONE_BEYOND: f64 = 128.0;
/// Within this of a player, a monster stays.
const KEPT_WITHIN: f64 = 32.0;
/// Ticks left alone before chance can take a monster.
const LEFT_ALONE_TICKS: u32 = 600;
/// The chance after that is 1 in this, each tick.
const ODDS: u32 = 800;
/// The tag of a mob that never goes away.
const PERSISTENCE: &str = "PersistenceRequired";

/// What happens to a monster this tick, `away` blocks squared from the nearest
/// player; `roll` is a number below [`ODDS`], 0 for the unlucky one.
fn goes(mob: &mut Monster, away: f64, roll: u32) -> bool {
    if away > GONE_BEYOND * GONE_BEYOND {
        return true;
    }
    if away < KEPT_WITHIN * KEPT_WITHIN {
        mob.left_alone_ticks = 0;
        return false;
    }
    mob.left_alone_ticks = mob.left_alone_ticks.saturating_add(1);
    mob.left_alone_ticks > LEFT_ALONE_TICKS && roll == 0
}

fn stays_for_good(mob: &Monster) -> bool {
    mob.other
        .get(PERSISTENCE)
        .and_then(Tag::as_i32)
        .is_some_and(|value| value != 0)
}

impl Game {
    /// Removes the monsters that players have left behind.
    pub(super) fn despawn_far_monsters(&mut self) {
        let players: Vec<[f64; 3]> = self
            .players
            .values()
            .filter(|player| player.game_mode != GameMode::Spectator)
            .map(|player| player.position)
            .collect();
        if players.is_empty() {
            return;
        }
        let mut gone = Vec::new();
        for (&entity_id, mob) in &mut self.monsters {
            if mob.dying_ticks.is_some() || stays_for_good(mob) {
                continue;
            }
            let away = players
                .iter()
                .map(|player| (0..3).map(|i| (player[i] - mob.position[i]).powi(2)).sum())
                .fold(f64::INFINITY, f64::min);
            let roll = self.random.next_int() % ODDS;
            if goes(mob, away, roll) {
                gone.push(entity_id);
            }
        }
        for entity_id in gone {
            if let Some(mut mob) = self.monsters.remove(&entity_id) {
                self.entity_work.note_gone(entity_id, &mut mob);
                self.remove_monster_for_viewers(entity_id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
