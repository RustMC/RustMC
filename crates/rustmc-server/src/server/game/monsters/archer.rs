//! Skeletons drawing their bow and shooting.
//!
//! Why: the drawn bow is the only warning players get, and clients show it only
//! when they are told.
//! Done: when the bow goes up and down, the time between shots, who is seen,
//! where the arrow is aimed, how far it strays and how much it hurts.
//! TODO: walking around the target while aiming, and tipped or enchanted
//! arrows. Skeletons still notice players behind walls; they only do not shoot.
//!
//! Sources: 325 shots at three difficulties, and targets that hide, on the
//! official Java 26.3 server (docs/provenance/animals-and-monsters.md).

use super::Monster;
use super::projectiles::Shot;
use crate::server::connection::ConnectionId;
use crate::server::game::Game;
use crate::server::game::blocks::PLAYER_HEIGHT;
use crate::server::game::combat::Difficulty;
use crate::server::game::reach::eye_position;

/// Furthest distance in blocks at which the bow goes up.
const RANGE: f64 = 15.0;
/// Ticks from raising the bow to the shot.
const DRAW_TICKS: u32 = 20;
/// The arrow starts this far below the eyes.
const ARROW_BELOW_EYES: f64 = 0.1;
/// Blocks per tick.
const ARROW_SPEED: f64 = 1.6;
/// The aim goes up by this much for each block of distance, as arrows fall.
const RISE_PER_BLOCK: f64 = 0.2;
/// The furthest an arrow strays on each axis, as a part of its speed, for each
/// step of inaccuracy.
const SPREAD_PER_STEP: f64 = 0.017_227_5;
/// Damage for each block per tick of the arrow's speed, before chance.
const DAMAGE: f64 = 2.0;
/// What each step of difficulty adds to it, and how far chance moves it.
const DAMAGE_PER_DIFFICULTY: f64 = 0.11;
const DAMAGE_CHANCE: f64 = 0.574;

/// Ticks from a shot to raising the bow again.
fn rest_ticks(difficulty: Difficulty) -> u32 {
    match difficulty {
        Difficulty::Hard => 20,
        _ => 40,
    }
}

/// How inaccurate skeletons are: 10 steps on Easy, 6 on Normal, 2 on Hard.
fn inaccuracy(difficulty: Difficulty) -> f64 {
    14.0 - 4.0 * f64::from(difficulty.id())
}

impl Monster {
    /// Lowers the bow, for example because the target is gone.
    pub(super) fn lower_bow(&mut self) {
        if self.bow_ticks.take().is_some() {
            self.bow_changed = true;
            self.meta_dirty = true;
        }
    }

    /// One tick of a skeleton with a target. Returns whether it shoots now. A
    /// raised bow stays up while the target hides, and shoots when it is seen.
    fn aim(&mut self, in_range: bool, difficulty: Difficulty, sees: impl FnOnce() -> bool) -> bool {
        if let Some(ticks) = self.bow_ticks {
            let ticks = (ticks + 1).min(DRAW_TICKS);
            self.bow_ticks = Some(ticks);
            if ticks < DRAW_TICKS || !sees() {
                return false;
            }
            self.lower_bow();
            self.attack_cooldown = rest_ticks(difficulty);
            return true;
        }
        if in_range && self.attack_cooldown == 0 && sees() {
            self.bow_ticks = Some(0);
            self.bow_changed = true;
            self.meta_dirty = true;
        }
        false
    }
}

impl Game {
    /// Lets a skeleton aim at a player `distance` blocks away. Returns its
    /// arrow when it shoots.
    pub(super) fn aim_bow(
        &mut self,
        mob: &mut Monster,
        target: ConnectionId,
        distance: f64,
    ) -> Option<Shot> {
        let player = self.players.get(&target)?;
        let feet = player.position;
        let player_eyes = eye_position(feet, player.sneaking);
        let [x, y, z] = mob.position;
        let eyes = [x, y + mob.kind.eye_height(), z];
        let difficulty = self.difficulty;
        let shoots = mob.aim(distance <= RANGE, difficulty, || {
            self.is_line_free(eyes, player_eyes)
        });
        if !shoots {
            return None;
        }
        // A number around 0, more often close to it, and never beyond 1.
        let mut chance = || self.random.next_double() - self.random.next_double();
        let from = [x, eyes[1] - ARROW_BELOW_EYES, z];
        let at = [feet[0], feet[1] + PLAYER_HEIGHT / 3.0, feet[2]];
        let stray = SPREAD_PER_STEP * inaccuracy(difficulty);
        let velocity = aim(from, at).map(|part| (part + stray * chance()) * ARROW_SPEED);
        let step = f64::from(difficulty.id());
        let damage = DAMAGE + DAMAGE_PER_DIFFICULTY * step + DAMAGE_CHANCE * chance();
        Some(Shot {
            shooter: mob.entity_id,
            from,
            velocity,
            damage,
        })
    }
}

/// The direction, of length 1, to shoot from `from` to hit `at`.
fn aim(from: [f64; 3], at: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = [0, 1, 2].map(|axis| at[axis] - from[axis]);
    let direction = [x, y + x.hypot(z) * RISE_PER_BLOCK, z];
    let length = direction.iter().map(|part| part * part).sum::<f64>().sqrt();
    if length == 0.0 {
        return direction;
    }
    direction.map(|part| part / length)
}

#[cfg(test)]
mod tests {
    use super::super::MonsterKind;
    use super::*;

    fn skeleton() -> Monster {
        Monster::new_for_test(MonsterKind::Skeleton, 1, [0.0; 3])
    }

    /// The ticks at which the bow goes up and at which it shoots.
    fn run(difficulty: Difficulty, ticks: u32, sees: impl Fn(u32) -> bool) -> (Vec<u32>, Vec<u32>) {
        let mut mob = skeleton();
        let (mut raised, mut shot) = (Vec::new(), Vec::new());
        for tick in 0..ticks {
            mob.attack_cooldown = mob.attack_cooldown.saturating_sub(1);
            let was_up = mob.bow_ticks.is_some();
            if mob.aim(true, difficulty, || sees(tick)) {
                shot.push(tick);
            }
            if !was_up && mob.bow_ticks.is_some() {
                raised.push(tick);
            }
        }
        (raised, shot)
    }

    #[test]
    fn the_bow_is_up_for_20_ticks_and_rests_as_long_as_measured() {
        let normal = (vec![0, 60, 120], vec![20, 80, 140]);
        assert_eq!(run(Difficulty::Easy, 150, |_| true), normal);
        assert_eq!(run(Difficulty::Normal, 150, |_| true), normal);
        let hard = (vec![0, 40, 80], vec![20, 60, 100]);
        assert_eq!(run(Difficulty::Hard, 110, |_| true), hard);
    }

    #[test]
    fn a_hidden_target_is_shot_when_it_comes_out() {
        let hidden = |tick: u32| !(5..70).contains(&tick);
        assert_eq!(run(Difficulty::Hard, 80, hidden), (vec![0], vec![70]));
        // Who was never seen is not aimed at.
        assert_eq!(run(Difficulty::Hard, 80, |_| false), (vec![], vec![]));
    }

    #[test]
    fn the_bow_goes_down_without_a_target_and_stays_down_out_of_range() {
        let mut mob = skeleton();
        assert!(!mob.aim(false, Difficulty::Easy, || true));
        assert_eq!(mob.bow_ticks, None);
        mob.aim(true, Difficulty::Easy, || true);
        assert_eq!(mob.bow_ticks, Some(0));
        mob.bow_changed = false;
        mob.lower_bow();
        assert!(mob.bow_ticks.is_none() && mob.bow_changed);
    }

    #[test]
    fn the_aim_rises_with_the_distance() {
        let [x, y, z] = aim([0.0, 1.64, 0.0], [0.0, 0.6, 8.0]);
        assert_eq!(x, 0.0);
        assert!((y / z - (0.6 - 1.64 + 1.6) / 8.0).abs() < 1e-12);
        assert!((y.hypot(z) - 1.0).abs() < 1e-12);
        assert_eq!(aim([1.0; 3], [1.0; 3]), [0.0; 3]);
    }
}
