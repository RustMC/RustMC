//! What a fall ends on, or passes through.
//!
//! Why: jumping into water or onto hay is how players come down from high
//! places, and sharp dripstone is how they make traps.
//!
//! Measured on the official Java 26.3 server with falls of the same height
//! (docs/provenance/harmful-blocks.md):
//! - Damage is the distance beyond three blocks, rounded down.
//! - Hay and honey leave a fifth of it, slime nothing. On a bed only half the
//!   distance counts.
//! - The tip of a dripstone that points up counts 2.5 blocks more and hurts
//!   twice as much.
//! - Water, cobwebs and berry bushes end the fall where the body touches them;
//!   powder snow, ladders, vines and scaffolding where the feet are in them.
//! - Each tick in lava halves the fall so far.
//!
//! Done: everything above.
//! TODO: bouncing off slime and beds is left to the client; Slow Falling, Jump
//! Boost and Feather Falling; farmland and turtle eggs under a fall.
//!
//! Sources: measurements on the official Java 26.3 server; its block tags
//! `fall_damage_resetting` and `beds`.

use super::super::Game;
use super::super::animals::physics::is_passable_block;
use super::super::falling::split_state;
use super::super::fluids::FluidKind;
use super::super::health::takes_damage;
use super::{
    Exposure, GROUND_DEPTH, Hazard, STANDING, Shape, away_squared, cells, fluid_in, short,
};
use crate::server::connection::ConnectionId;
use crate::vanilla::feature::BlockTags;

/// Blocks a player can fall without damage.
const SAFE_DISTANCE: f64 = 3.0;
/// Keeps a height that is a hair too low from costing a point of damage.
const ROUNDING: f64 = 1.0e-6;
/// What is left of the damage on soft blocks, and of the distance on beds.
const FIFTH: f64 = 0.2;
const HALF: f64 = 0.5;
/// Blocks that a dripstone's tip adds to the fall, and how much more it hurts.
const TIP_DISTANCE: f64 = 2.5;
const TIP_FACTOR: f64 = 2.0;

/// The block a fall ends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    Hard,
    /// Hay or honey.
    Soft,
    Bed,
    Slime,
    DripstoneTip,
}

impl Ground {
    fn of(state: &str, tags: &BlockTags) -> Self {
        let (base, properties) = split_state(state);
        let has = |pair: &str| properties.split(',').any(|other| other == pair);
        match short(state) {
            "hay_block" | "honey_block" => Self::Soft,
            "slime_block" => Self::Slime,
            "pointed_dripstone" if has("thickness=tip") && has("vertical_direction=up") => {
                Self::DripstoneTip
            }
            _ if tags.contains("minecraft:beds", base) => Self::Bed,
            _ => Self::Hard,
        }
    }

    /// The damage of a fall of `distance` blocks, if there is any.
    fn damage(self, distance: f64) -> Option<(f32, Hazard)> {
        let (counted, factor, hazard) = match self {
            Self::Hard => (distance, 1.0, Hazard::Fall),
            Self::Soft => (distance, FIFTH, Hazard::Fall),
            Self::Bed => (distance * HALF, 1.0, Hazard::Fall),
            Self::Slime => return None,
            Self::DripstoneTip => (distance + TIP_DISTANCE, TIP_FACTOR, Hazard::Stalagmite),
        };
        let damage = ((counted + ROUNDING - SAFE_DISTANCE) * factor).floor();
        (damage > 0.0).then_some((damage as f32, hazard))
    }
}

/// The ground below a body that landed at `position`: of the columns that
/// hold them, the one nearest to their middle.
fn ground<'a>(
    [x, y, z]: [f64; 3],
    half_width: f64,
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> Ground {
    let below = (y - GROUND_DEPTH).floor() as i32;
    let feet = y.floor() as i32;
    let holds = |cx, cy, cz| state_at(cx, cy, cz).is_some_and(|state| !is_passable_block(state));
    cells(x - half_width, x + half_width)
        .flat_map(|cx| cells(z - half_width, z + half_width).map(move |cz| (cx, cz)))
        .filter(|&(cx, cz)| holds(cx, below, cz) || holds(cx, feet, cz))
        .min_by(|a, b| away_squared((x, z), *a).total_cmp(&away_squared((x, z), *b)))
        .and_then(|(cx, cz)| state_at(cx, below, cz))
        .map_or(Ground::Hard, |state| Ground::of(state, tags))
}

/// Whether a body at `position` touches something that ends a fall.
fn is_held<'a>(
    [x, y, z]: [f64; 3],
    shape: Shape,
    state_at: &impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> bool {
    let Shape {
        half_width, height, ..
    } = shape;
    cells(x - half_width, x + half_width).any(|cx| {
        cells(z - half_width, z + half_width).any(|cz| {
            cells(y, y + height).any(|cy| {
                state_at(cx, cy, cz).is_some_and(|state| {
                    matches!(short(state), "cobweb" | "sweet_berry_bush")
                        || matches!(fluid_in(state), Some((FluidKind::Water, level))
                            if y < f64::from(cy) + level)
                })
            })
        })
    })
}

/// Whether the feet pass something that ends a fall. A fast fall may skip a
/// whole block between two moves, so every height on the way is looked at.
fn passes_brake<'a>(
    from: [f64; 3],
    to: [f64; 3],
    tags: &BlockTags,
    state_at: &impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> bool {
    let fallen = from[1] - to[1];
    (to[1].floor() as i32..=from[1].max(to[1]).floor() as i32).any(|cy| {
        let part = if fallen > 0.0 {
            ((from[1] - f64::from(cy)) / fallen).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let at = |axis: usize| (from[axis] + (to[axis] - from[axis]) * part).floor() as i32;
        state_at(at(0), cy, at(2)).is_some_and(|state| {
            short(state) == "powder_snow"
                || tags.contains("minecraft:fall_damage_resetting", split_state(state).0)
                || (f64::from(cy) > to[1] && matches!(fluid_in(state), Some((FluidKind::Water, _))))
        })
    })
}

/// The height from which a fall counts anew after a move, if something on the
/// way from `from` to `to` ended it. Official: what the body touches holds it to
/// the end of the move, what the feet pass only until they moved on.
fn new_start<'a>(
    from: [f64; 3],
    to: [f64; 3],
    shape: Shape,
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> Option<f64> {
    if is_held(from, shape, &state_at) || is_held(to, shape, &state_at) {
        Some(to[1])
    } else {
        passes_brake(from, to, tags, &state_at).then_some(from[1])
    }
}

/// Follows the fall of a mob that moved `from` one place `to` another; the hit
/// when it ends.
pub(super) fn mob_fall<'a>(
    exposure: &mut Exposure,
    (from, to): ([f64; 3], [f64; 3]),
    on_ground: bool,
    shape: Shape,
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> Option<(f32, Hazard)> {
    if from[1] <= to[1] && exposure.fall_distance(to[1]) <= 0.0 {
        exposure.reset_fall();
        return None;
    }
    let start = new_start(from, to, shape, tags, &state_at);
    if start.is_some() {
        exposure.reset_fall();
    }
    let distance = exposure.moved(start.unwrap_or(from[1]), to[1], on_ground, true)?;
    ground(to, shape.half_width, tags, state_at).damage(distance)
}

impl Game {
    /// Follows the fall of a player who moved from `from` to where they are
    /// now, and hurts them when it ends.
    pub(in crate::server::game) fn after_move(
        &mut self,
        id: ConnectionId,
        from: [f64; 3],
        on_ground: bool,
    ) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        let to = player.position;
        let state_at = |x, y, z| {
            let state = self.store.block(x, y, z)?;
            self.source.tables.state_name(state)
        };
        let falling = from[1] > to[1] || player.health.exposure.fall_distance(to[1]) > 0.0;
        let new_start = falling
            .then(|| new_start(from, to, STANDING, &self.block_tags, state_at))
            .flatten();
        let ground = if falling && on_ground {
            ground(to, STANDING.half_width, &self.block_tags, state_at)
        } else {
            Ground::Hard
        };
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        if new_start.is_some() {
            player.health.exposure.reset_fall();
        }
        let distance = player.health.exposure.moved(
            new_start.unwrap_or(from[1]),
            to[1],
            on_ground,
            takes_damage(player.game_mode),
        );
        if let Some((damage, hazard)) = distance.and_then(|distance| ground.damage(distance)) {
            self.hurt_by_world(id, damage, hazard);
        }
    }
}

#[cfg(test)]
mod tests;
