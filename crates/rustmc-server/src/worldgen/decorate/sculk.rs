//! Sculk patches: charges that wander over cave walls and turn them.
//!
//! Why: the deep dark is covered by charges that creep along veins, turn the
//! block behind a vein into sculk, put out new veins around it and now and
//! then grow a sensor or a shrieker.
//! Done: `sculk_patch` with the spreading rules world generation uses. Not
//! done: nothing known.
//!
//! Sources: minecraft.wiki `Sculk`, `Sculk Catalyst`, `Sculk Vein`, `Sculk
//! Shrieker`, `Configured feature`; checked against official worlds.

use std::sync::Arc;

use serde_json::Value;

use super::cave::shuffle;
use super::feature::{Placer, Pos};
use super::multiface::{Faces, bit, read, side, write};
use super::plants::Plants;
use super::provider::{Loader, int, int_or};
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::blocks::{AIR, StateSet};
use crate::worldgen::{Region, State};

/// Out of this many moments, a charge is spent in one.
const DECAY_RATE: i32 = 5;
/// Out of this many spent moments on sculk, one costs charge.
const EXTRA_DECAY_RATE: i32 = 10;
/// Charge a sensor or shrieker costs.
const GROWTH_COST: i32 = 50;
/// Out of this many growths, one is a shrieker.
const SHRIEKER_ODDS: i32 = 11;
/// No growth when more than this many stand within four blocks and two up.
const MAX_GROWTHS: usize = 2;
/// How far sideways a charge may leave the start.
const MAX_DISTANCE: i32 = 15;
/// Most charges alive at once.
const MAX_CHARGES: i32 = 32;
/// The distance at which decay reaches its full cost.
const FULL_DECAY_DISTANCE: f64 = 23.0;

/// The 18 neighbours that share a face or an edge, x fastest.
const NEIGHBOURS: [Pos; 18] = [
    (0, -1, -1),
    (-1, 0, -1),
    (0, 0, -1),
    (1, 0, -1),
    (0, 1, -1),
    (-1, -1, 0),
    (0, -1, 0),
    (1, -1, 0),
    (-1, 0, 0),
    (1, 0, 0),
    (-1, 1, 0),
    (0, 1, 0),
    (1, 1, 0),
    (0, -1, 1),
    (-1, 0, 1),
    (0, 0, 1),
    (1, 0, 1),
    (0, 1, 1),
];

/// A patch of sculk around an open block next to a wall.
#[derive(Debug)]
pub struct SculkPatch {
    plants: Arc<Plants>,
    veins: Faces,
    sculk: State,
    water: State,
    sensor: State,
    shrieker: State,
    inhibitors: StateSet,
    replaceable: StateSet,
    /// What veins next to it make worth moving to.
    substrate: StateSet,
    charges: i32,
    amount: i32,
    attempts: i32,
    rounds: i32,
    growth_rounds: i32,
}

/// One wandering charge.
struct Charge {
    at: Pos,
    amount: i32,
    /// Moments until it acts again.
    wait: bool,
    /// Whether it may stay on a block that is not sculk once more.
    grace: bool,
    /// Vein faces it last stood on; none before its first step.
    faces: Option<usize>,
}

impl SculkPatch {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let blocks = loader.blocks;
        let named = |name: &str| {
            blocks
                .default_state(name)
                .ok_or_else(|| format!("unknown block {name}"))
        };
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            veins: Faces::new(blocks, "minecraft:sculk_vein")?,
            sculk: named("minecraft:sculk")?,
            water: named("minecraft:water")?,
            sensor: named("minecraft:sculk_sensor")?,
            shrieker: blocks.with(named("minecraft:sculk_shrieker")?, "can_summon", "true"),
            inhibitors: blocks.tag("minecraft:sculk_growth_inhibitors"),
            replaceable: blocks.tag("minecraft:sculk_replaceable_world_gen"),
            substrate: blocks.tag("minecraft:sculk_replaceable"),
            charges: int(value, "charge_count")?.min(MAX_CHARGES),
            amount: int(value, "amount_per_charge")?,
            attempts: int(value, "spread_attempts")?,
            rounds: int_or(value, "spread_rounds", 1)?,
            growth_rounds: int_or(value, "growth_rounds", 0)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, start: Pos) -> bool {
        let region = &mut *placer.region;
        if !region.contains(start.0, start.1, start.2) || !self.can_start(region, start) {
            return false;
        }
        for round in 0..self.rounds + self.growth_rounds {
            let mut charges: Vec<Charge> = (0..self.charges)
                .map(|_| Charge {
                    at: start,
                    amount: self.amount,
                    wait: false,
                    grace: true,
                    faces: None,
                })
                .collect();
            for _ in 0..self.attempts {
                for charge in &mut charges {
                    self.step(region, placer.random, start, charge, round < self.rounds);
                }
                charges.retain(|charge| charge.amount > 0);
            }
        }
        true
    }

    fn can_start(&self, region: &Region<'_>, start: Pos) -> bool {
        let state = read(region, start);
        let blocks = region.blocks;
        state == self.sculk
            || self.veins.members.contains(state)
            || (blocks.is_air(state) || state == self.water)
                && Direction::ALL
                    .into_iter()
                    .any(|way| self.plants.is_sturdy(read(region, side(way, start))))
    }

    /// Lets one charge act: grow veins, use itself up, move on.
    fn step(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        start: Pos,
        charge: &mut Charge,
        spreads: bool,
    ) {
        if charge.wait {
            charge.wait = false;
            return;
        }
        if spreads {
            self.put_out_veins(region, charge);
        }
        let state = read(region, charge.at);
        let on_vein = self.veins.members.contains(state);
        charge.amount = if state == self.sculk {
            self.use_on_sculk(region, random, start, charge)
        } else if on_vein {
            if spreads && self.turn_wall(region, random, charge.at) {
                charge.amount - 1
            } else if random.next_int_bounded(DECAY_RATE) == 0 {
                charge.amount / 2
            } else {
                charge.amount
            }
        } else if charge.grace {
            charge.amount
        } else {
            0
        };
        if charge.amount <= 0 {
            self.tidy(region, charge.at);
            return;
        }
        if let Some(next) = self.next_position(region, random, charge.at) {
            self.tidy(region, charge.at);
            charge.at = next;
            let (dx, dz) = (next.0 - start.0, next.2 - start.2);
            if dx * dx + dz * dz >= MAX_DISTANCE * MAX_DISTANCE {
                charge.amount = 0;
                return;
            }
        }
        let now = read(region, charge.at);
        if let Some(faces) = self.veins.bits(now) {
            charge.faces = Some(faces);
        } else if now == self.sculk {
            charge.faces = Some(0);
        }
        charge.grace = state == self.sculk || on_vein;
        charge.wait = true;
    }

    fn put_out_veins(&self, region: &mut Region<'_>, charge: &Charge) {
        let state = read(region, charge.at);
        if state == self.sculk || self.veins.members.contains(state) {
            self.veins
                .spread_all(region, &self.plants, charge.at, false);
            return;
        }
        match charge.faces {
            None => {
                self.veins.spread_all(region, &self.plants, charge.at, true);
            }
            Some(0) => {
                self.veins
                    .spread_all(region, &self.plants, charge.at, false);
            }
            Some(faces) => {
                // The vein it stood on is gone: grow it again.
                if !region.blocks.is_air(state) && !region.blocks.has_water(state) {
                    return;
                }
                let held = Direction::ALL
                    .into_iter()
                    .filter(|way| faces & bit(*way) != 0)
                    .filter(|way| self.plants.is_sturdy(read(region, side(*way, charge.at))))
                    .fold(0, |held, way| held | bit(way));
                if held != 0 {
                    let vein = self.veins.covering(region.blocks, state, held);
                    write(region, charge.at, vein);
                }
            }
        }
    }

    /// What is left of a charge after a moment on sculk.
    fn use_on_sculk(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        start: Pos,
        charge: &Charge,
    ) -> i32 {
        let amount = charge.amount;
        if random.next_int_bounded(DECAY_RATE) != 0 {
            return amount;
        }
        let at_start = charge.at == start;
        if !at_start && self.can_grow(region, charge.at) {
            if random.next_int_bounded(GROWTH_COST) < amount {
                let growth = if random.next_int_bounded(SHRIEKER_ODDS) == 0 {
                    self.shrieker
                } else {
                    self.sensor
                };
                let above = side(Direction::Up, charge.at);
                let wet = region.blocks.has_water(read(region, above));
                let growth = if wet {
                    self.plants.in_water(growth)
                } else {
                    growth
                };
                write(region, above, growth);
            }
            return (amount - GROWTH_COST).max(0);
        }
        if random.next_int_bounded(EXTRA_DECAY_RATE) != 0 {
            amount
        } else if at_start {
            amount - 1
        } else {
            let (dx, dy, dz) = (
                charge.at.0 - start.0,
                charge.at.1 - start.1,
                charge.at.2 - start.2,
            );
            let away = f64::from(dx * dx + dy * dy + dz * dz).sqrt() - 1.0;
            let share = (away / FULL_DECAY_DISTANCE).powi(2).min(1.0);
            amount - ((f64::from(amount) * share * 0.5) as i32).max(1)
        }
    }

    fn can_grow(&self, region: &Region<'_>, (x, y, z): Pos) -> bool {
        let above = region.get(x, y + 1, z);
        if !region.blocks.is_air(above) && above != self.water {
            return false;
        }
        (-4..=4)
            .flat_map(|dx| (-4..=4).map(move |dz| (dx, dz)))
            .flat_map(|(dx, dz)| (0..=2).map(move |dy| (x + dx, y + dy, z + dz)))
            .filter(|at| self.inhibitors.contains(read(region, *at)))
            .count()
            <= MAX_GROWTHS
    }

    /// Turns one block behind a vein into sculk and veins its surroundings.
    fn turn_wall(&self, region: &mut Region<'_>, random: &mut DecorationRandom, at: Pos) -> bool {
        let faces = self.veins.bits(read(region, at)).unwrap_or(0);
        let mut ways = Direction::ALL;
        shuffle(&mut ways, random);
        for way in ways {
            let wall = side(way, at);
            if faces & bit(way) == 0 || !self.replaceable.contains(read(region, wall)) {
                continue;
            }
            write(region, wall, self.sculk);
            self.veins.spread_all(region, &self.plants, wall, false);
            for other in Direction::ALL {
                if other != way.opposite() {
                    self.tidy(region, side(other, wall));
                }
            }
            return true;
        }
        false
    }

    /// Takes away the faces of a vein that lie on sculk.
    fn tidy(&self, region: &mut Region<'_>, at: Pos) {
        let state = read(region, at);
        let Some(faces) = self.veins.bits(state) else {
            return;
        };
        let left = Direction::ALL
            .into_iter()
            .filter(|way| faces & bit(*way) != 0 && read(region, side(*way, at)) != self.sculk)
            .fold(0, |left, way| left | bit(way));
        let new = if left != 0 {
            self.veins.covering(region.blocks, state, left)
        } else if region.blocks.has_water(state) {
            self.water
        } else {
            AIR
        };
        write(region, at, new);
    }

    /// The sculk or vein a charge moves to: the first vein with something to
    /// turn behind it, else the last one found.
    fn next_position(
        &self,
        region: &Region<'_>,
        random: &mut DecorationRandom,
        at: Pos,
    ) -> Option<Pos> {
        let mut offsets = NEIGHBOURS;
        shuffle(&mut offsets, random);
        let mut found = None;
        for offset in offsets {
            let to = (at.0 + offset.0, at.1 + offset.1, at.2 + offset.2);
            let state = read(region, to);
            let faces = self.veins.bits(state);
            if faces.is_none() && state != self.sculk || !self.reaches(region, at, offset) {
                continue;
            }
            found = Some(to);
            let useful = |way: &Direction| {
                faces.is_some_and(|faces| faces & bit(*way) != 0)
                    && self.substrate.contains(read(region, side(*way, to)))
            };
            if Direction::ALL.iter().any(useful) {
                break;
            }
        }
        found
    }

    /// Whether a step is not blocked: over an edge, one of both ways round
    /// must be open.
    fn reaches(&self, region: &Region<'_>, (x, y, z): Pos, (dx, dy, dz): Pos) -> bool {
        dx.abs() + dy.abs() + dz.abs() == 1
            || [(dx, 0, 0), (0, dy, 0), (0, 0, dz)]
                .into_iter()
                .filter(|step| *step != (0, 0, 0))
                .any(|(dx, dy, dz)| !self.plants.is_sturdy(region.get(x + dx, y + dy, z + dz)))
    }
}
