//! What the world has done to a living thing so far: its breath, the fire on
//! it, its frost and its fall.
//!
//! Why: players, animals and monsters drown, burn, freeze and fall by the same
//! clocks, so there is one set of them.
//!
//! Done: air, burning and falling (the frost moves on in `freeze`), and how a
//! mob's are kept in its tags.
//! TODO: Water Breathing, Respiration and Fire Resistance.
//!
//! Sources: docs/provenance/harmful-blocks.md.

use std::collections::BTreeMap;

use super::{Hazard, Surroundings};
use crate::java_wire::put_varint;
use crate::server::game::appearance::{
    FLAG_ON_FIRE, META_ENTITY_FLAGS, META_FROZEN, TYPE_BYTE, TYPE_VARINT,
};
use crate::storage::nbt::Tag;
use crate::storage::players::{
    FROZEN_TAG, FULL_AIR, FULLY_FROZEN, MIN_AIR, NOT_BURNING, PlayerData,
};

/// Air regained per tick out of water.
const AIR_GAIN: i32 = 4;
/// Burning time lava gives, in ticks.
const LAVA_BURN_TICKS: i32 = 300;
/// Burning time fire gives once its timer reaches 0.
pub(super) const FIRE_BURN_TICKS: i32 = 160;
/// Ticks between two hits of one who burns.
const BURN_INTERVAL: i32 = 20;
const BURN_DAMAGE: f32 = 1.0;
const DROWN_DAMAGE: f32 = 2.0;
const LAVA_DAMAGE: f32 = 4.0;
/// Magma blocks, cactus and walls.
const BLOCK_DAMAGE: f32 = 1.0;

const AIR_TAG: &str = "Air";
const FIRE_TAG: &str = "Fire";
const FALL_TAG: &str = "fall_distance";

/// The clocks of a body in danger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exposure {
    /// Ticks of breath left; below 0 while drowning.
    pub air: i32,
    /// Ticks left burning when above 0.
    pub fire: i32,
    /// Ticks spent in powder snow, up to `FULLY_FROZEN`.
    pub frozen: i32,
    /// Highest point of the current fall, while airborne.
    fall_peak: Option<f64>,
    /// Where the burning timer rests: a player is in a fire for 20 ticks before
    /// they burn, a mob burns at once.
    unlit: i32,
}

/// The hits of one tick, and whether water or snow put a fire out.
#[derive(Debug, Default, PartialEq)]
pub struct Harmed {
    pub hits: Vec<(f32, Hazard)>,
    pub extinguished: bool,
    /// The powder snow the player touches is gone.
    pub melted: bool,
}

impl Exposure {
    /// Moves air and the burning timer on by one tick. `flicker` is what a fire
    /// adds to one who already burns: for players a random 1 or 2 ticks.
    pub fn tick_harm(&mut self, at: &Surroundings, flicker: i32) -> Harmed {
        let mut harmed = Harmed::default();
        if at.powder_snow.is_some() && self.fire > 0 {
            harmed.melted = true;
            harmed.extinguished = true;
            self.fire = self.unlit;
        }
        if at.in_water {
            harmed.extinguished |= self.fire > 0;
            self.fire = self.unlit;
        }
        if self.fire > 0 {
            if self.fire % BURN_INTERVAL == 0 && !at.in_lava {
                harmed.hits.push((BURN_DAMAGE, Hazard::Burning));
            }
            self.fire -= 1;
        }
        if at.in_wall {
            harmed.hits.push((BLOCK_DAMAGE, Hazard::Wall));
        }
        if at.eyes_in_water {
            self.air -= 1;
            if self.air <= MIN_AIR {
                self.air = 0;
                harmed.hits.push((DROWN_DAMAGE, Hazard::Drown));
            }
        } else {
            self.air = (self.air + AIR_GAIN).min(FULL_AIR);
        }
        if at.cactus {
            harmed.hits.push((BLOCK_DAMAGE, Hazard::Cactus));
        }
        if let Some(damage) = at.campfire {
            harmed.hits.push((damage, Hazard::Campfire));
        }
        if at.magma {
            harmed.hits.push((BLOCK_DAMAGE, Hazard::HotFloor));
        }
        if let Some(damage) = at.fire {
            self.fire += if self.fire < 0 { 1 } else { flicker };
            if self.fire >= 0 {
                self.fire = self.fire.max(FIRE_BURN_TICKS);
            }
            harmed.hits.push((damage, Hazard::Fire));
        }
        if at.in_lava {
            self.fire = self.fire.max(LAVA_BURN_TICKS);
            harmed.hits.push((LAVA_DAMAGE, Hazard::Lava));
        }
        if at.fire.is_none() && !at.in_lava && self.fire <= 0 {
            self.fire = self.unlit;
        }
        harmed
    }

    /// Puts air and the burning timer back to rest, as for a player who takes
    /// no damage.
    pub fn rest(&mut self) {
        self.air = FULL_AIR;
        self.fire = self.unlit;
    }

    /// Tracks a move from height `from` to `y`; returns how far the player
    /// fell when they land.
    pub fn moved(&mut self, from: f64, y: f64, on_ground: bool, takes_damage: bool) -> Option<f64> {
        if !takes_damage {
            self.fall_peak = None;
            return None;
        }
        let peak = self.fall_peak.take().unwrap_or(from).max(y);
        if !on_ground {
            self.fall_peak = Some(peak);
            return None;
        }
        (peak > y).then_some(peak - y)
    }

    /// Blocks fallen so far, at height `y`.
    pub fn fall_distance(&self, y: f64) -> f64 {
        self.fall_peak.map_or(0.0, |peak| (peak - y).max(0.0))
    }

    /// Forgets the current fall, as a teleport does.
    pub fn reset_fall(&mut self) {
        self.fall_peak = None;
    }

    /// Halves the fall so far of one in lava at height `y`.
    pub(super) fn slow_fall(&mut self, y: f64) {
        self.fall_peak = self.fall_peak.map(|peak| y + (peak - y) / 2.0);
    }

    /// Whether others see another fire or frost than they were `shown`.
    pub fn looks_different(&self, shown: &Self) -> bool {
        self.is_burning() != shown.is_burning() || self.frozen != shown.frozen
    }

    /// Adds the fire and the frost others see to a mob's entity data: what there
    /// is of them, and if they were `shown` some, also that there is none now.
    pub fn put_entries(&self, shown: &Self, body: &mut Vec<u8>) {
        if self.is_burning() || shown.is_burning() {
            let flags = if self.is_burning() { FLAG_ON_FIRE } else { 0 };
            body.extend([META_ENTITY_FLAGS, TYPE_BYTE, flags]);
        }
        if self.frozen > 0 || shown.frozen > 0 {
            body.extend([META_FROZEN, TYPE_VARINT]);
            put_varint(self.frozen as u32, body);
        }
    }

    pub fn is_burning(&self) -> bool {
        self.fire > 0
    }

    /// A player's, as they left at height `y`.
    pub fn of_player(saved: &PlayerData, y: f64) -> Self {
        Self {
            air: saved.air,
            fire: saved.fire,
            frozen: saved.frozen,
            fall_peak: (saved.fall_distance > 0.0).then_some(y + saved.fall_distance),
            unlit: NOT_BURNING,
        }
    }

    /// A mob's at height `y`, from the tags it was saved with.
    pub fn of_mob(tags: &BTreeMap<String, Tag>, y: f64) -> Self {
        let number = |name| tags.get(name).and_then(Tag::as_i32);
        let fallen = match tags.get(FALL_TAG) {
            Some(Tag::Double(fallen)) if fallen.is_finite() && *fallen > 0.0 => Some(*fallen),
            _ => None,
        };
        Self {
            air: number(AIR_TAG).unwrap_or(FULL_AIR).clamp(MIN_AIR, FULL_AIR),
            fire: number(FIRE_TAG).unwrap_or(0).clamp(0, i32::from(i16::MAX)),
            frozen: number(FROZEN_TAG).unwrap_or(0).clamp(0, FULLY_FROZEN),
            fall_peak: fallen.map(|fallen| y + fallen),
            unlit: 0,
        }
    }

    /// Puts a mob's at height `y` among its tags.
    pub fn write(&self, tags: &mut BTreeMap<String, Tag>, y: f64) {
        for (name, tag) in [
            (AIR_TAG, Tag::Short(self.air as i16)),
            (FIRE_TAG, Tag::Short(self.fire as i16)),
            (FALL_TAG, Tag::Double(self.fall_distance(y))),
        ] {
            tags.insert(name.to_owned(), tag);
        }
        // The official server leaves the frost out where there is none.
        tags.remove(FROZEN_TAG);
        if self.frozen > 0 {
            tags.insert(FROZEN_TAG.to_owned(), Tag::Int(self.frozen));
        }
    }
}

impl Default for Exposure {
    /// A player's who is out of danger.
    fn default() -> Self {
        Self {
            air: FULL_AIR,
            fire: NOT_BURNING,
            frozen: 0,
            fall_peak: None,
            unlit: NOT_BURNING,
        }
    }
}
