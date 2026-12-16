//! Root placers: the stilts a mangrove stands on.
//!
//! Why: a mangrove's trunk starts above the ground or water; roots carry it
//! down to solid ground and must all fit before anything is written.
//! Done: the mangrove root placer with muddy roots, water-filled roots and
//! moss carpets. Not done: nothing the Overworld uses is missing.
//!
//! Sources: the official 26.3 mangrove features and their block tags;
//! minecraft.wiki `Tree definition` and `Mangrove`.

use serde_json::Value;

use super::super::provider::{IntProvider, Loader, StateProvider, float_or, int, kind, need};
use super::growth::{Growth, Pos, SIDES, Side, manhattan, moved};
use crate::worldgen::blocks::StateSet;

/// A root placer.
#[derive(Debug)]
pub struct Roots {
    root: StateProvider,
    trunk_offset: IntProvider,
    /// Chance and state of a block on top of a root.
    above: Option<(f32, StateProvider)>,
    /// What roots grow through besides what trees replace.
    through: StateSet,
    muddy_in: StateSet,
    muddy: StateProvider,
    max_width: i32,
    max_length: i32,
    skew: f32,
}

/// Longest root accepted, the game's own limit; it bounds the recursion.
const MAX_LENGTH: i32 = 64;
/// Distance before the widest allowed one at which roots bend downwards.
const BEND: i32 = 3;

impl Roots {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let kind = kind(value).ok_or("root placer without a type")?;
        if kind != "mangrove_root_placer" {
            return Err(format!("root placer {kind}"));
        }
        let placement = need(value, "mangrove_root_placement")?;
        let above = match value.get("above_root_placement") {
            Some(above) => Some((
                float_or(above, "above_root_placement_chance", 0.0)?,
                StateProvider::parse(need(above, "above_root_provider")?, loader)?,
            )),
            None => None,
        };
        let set = |key: &str| Ok::<_, String>(loader.blocks.holder_set(need(placement, key)?));
        Ok(Self {
            root: StateProvider::parse(need(value, "root_provider")?, loader)?,
            trunk_offset: IntProvider::parse(need(value, "trunk_offset_y")?)?,
            above,
            through: set("can_grow_through")?,
            muddy_in: set("muddy_roots_in")?,
            muddy: StateProvider::parse(need(placement, "muddy_roots_provider")?, loader)?,
            max_width: int(placement, "max_root_width")?,
            max_length: int(placement, "max_root_length")?.clamp(1, MAX_LENGTH),
            skew: float_or(placement, "random_skew_chance", 0.0)?,
        })
    }

    /// Draws where the trunk starts above the tree's position.
    pub fn trunk_origin(&self, growth: &mut Growth<'_, '_>, at: Pos) -> Pos {
        moved(at, 0, self.trunk_offset.sample(growth.random), 0)
    }

    fn fits(&self, growth: &Growth<'_, '_>, at: Pos) -> bool {
        let state = growth.get(at);
        growth.region.contains(at.0, at.1, at.2)
            && (growth.rules.replaceable.contains(state) || self.through.contains(state))
    }

    /// Writes the roots between the ground and the trunk; false, with
    /// nothing written, when one of them has no end.
    pub fn grow(&self, growth: &mut Growth<'_, '_>, ground: Pos, trunk: Pos) -> bool {
        if !(ground.1..trunk.1).all(|y| self.fits(growth, (ground.0, y, ground.2))) {
            return false;
        }
        let mut roots = vec![moved(trunk, 0, -1, 0)];
        for side in SIDES {
            let start = moved(trunk, side.dx, 0, side.dz);
            let mut branch = Vec::new();
            if !self.explore(growth, start, side, trunk, &mut branch, 0) {
                return false;
            }
            roots.append(&mut branch);
            roots.push(start);
        }
        for at in roots {
            self.put(growth, at);
        }
        true
    }

    /// Follows a root from `at` until it can go no further.
    fn explore(
        &self,
        growth: &mut Growth<'_, '_>,
        at: Pos,
        side: Side,
        trunk: Pos,
        roots: &mut Vec<Pos>,
        length: i32,
    ) -> bool {
        if length == self.max_length || roots.len() as i32 > self.max_length {
            return false;
        }
        for next in self.steps(growth, at, side, trunk).into_iter().flatten() {
            if self.fits(growth, next) {
                roots.push(next);
                if !self.explore(growth, next, side, trunk, roots, length + 1) {
                    return false;
                }
            }
        }
        true
    }

    /// Where a root goes next: down, sideways, or both at its widest part.
    fn steps(
        &self,
        growth: &mut Growth<'_, '_>,
        at: Pos,
        side: Side,
        trunk: Pos,
    ) -> [Option<Pos>; 2] {
        let below = moved(at, 0, -1, 0);
        let beside = moved(at, side.dx, 0, side.dz);
        let distance = manhattan(at, trunk);
        if distance > self.max_width {
            [Some(below), None]
        } else if distance > self.max_width - BEND {
            let split = growth.random.next_float() < self.skew;
            [Some(below), split.then(|| moved(beside, 0, -1, 0))]
        } else if growth.random.next_float() < self.skew {
            [Some(below), None]
        } else if growth.random.next_bool() {
            [Some(beside), None]
        } else {
            [Some(below), None]
        }
    }

    fn put(&self, growth: &mut Growth<'_, '_>, at: Pos) {
        let current = growth.get(at);
        let blocks = growth.region.blocks;
        if self.muddy_in.contains(current) {
            if let Some(state) = growth.sample(&self.muddy, at) {
                growth.set(at, state);
                growth.roots.push(at);
            }
            return;
        }
        if !self.fits(growth, at) {
            return;
        }
        let Some(mut state) = growth.sample(&self.root, at) else {
            return;
        };
        if blocks.has_water(current) {
            state = blocks.with(state, "waterlogged", "true");
        }
        growth.set(at, state);
        growth.roots.push(at);
        if let Some((chance, above)) = &self.above {
            let on_top = moved(at, 0, 1, 0);
            if growth.random.next_float() < *chance
                && growth.is_air(on_top)
                && let Some(state) = growth.sample(above, on_top)
            {
                growth.set(on_top, state);
            }
        }
    }
}
