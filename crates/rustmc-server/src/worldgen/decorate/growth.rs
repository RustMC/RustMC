//! Large plants that are not trees: huge mushrooms, bamboo and coral.
//!
//! Why: each is a small fixed procedure of its own.
//! Done: `huge_brown_mushroom`, `huge_red_mushroom`, `bamboo`, `coral_tree`
//! and `coral_claw`. Not done: nothing known.
//!
//! Sources: minecraft.wiki `Huge Mushroom`, `Bamboo`, `Coral Reef`,
//! `Configured feature`.

use std::sync::Arc;

use serde_json::Value;

use super::cave::shuffle;
use super::feature::{Placer, Pos};
use super::placement::Placed;
use super::plants::{Plants, SIDES};
use super::predicate::Predicate;
use super::provider::{Loader, StateProvider, float_or, int_or, need};
use crate::vanilla::feature::HeightmapKind;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::{MAX_Y, MIN_Y};
use crate::worldgen::{Region, State};

/// A mushroom as tall as a tree.
#[derive(Debug)]
pub struct HugeMushroom {
    brown: bool,
    ground: Predicate,
    cap: StateProvider,
    stem: StateProvider,
    radius: i32,
}

impl HugeMushroom {
    pub fn parse(value: &Value, loader: &Loader<'_>, brown: bool) -> Result<Self, String> {
        Ok(Self {
            brown,
            ground: Predicate::parse(need(value, "can_place_on")?, loader)?,
            cap: StateProvider::parse(need(value, "cap_provider")?, loader)?,
            stem: StateProvider::parse(need(value, "stem_provider")?, loader)?,
            radius: int_or(value, "foliage_radius", 2)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        let mut height = placer.random.next_int_bounded(3) + 4;
        if placer.random.next_int_bounded(12) == 0 {
            height *= 2;
        }
        if !self.fits(placer.region, at, height) {
            return false;
        }
        if self.brown {
            self.brown_cap(placer, at, height);
        } else {
            self.red_cap(placer, at, height);
        }
        let (x, y, z) = at;
        for y in y..y + height {
            if !placer.region.blocks.is_opaque(placer.region.get(x, y, z))
                && let Some(state) = self.stem.sample(placer.region, placer.random, x, y, z)
            {
                placer.region.set(x, y, z, state);
            }
        }
        true
    }

    fn fits(&self, region: &Region<'_>, (x, y, z): Pos, height: i32) -> bool {
        if y < MIN_Y + 1 || y + height + 1 > MAX_Y || !self.ground.test(region, x, y - 1, z) {
            return false;
        }
        (0..=height).all(|up| {
            let wide = if self.brown { up > 3 } else { up >= height - 3 };
            let reach = if wide { self.radius } else { 0 };
            (-reach..=reach).all(|dx| {
                (-reach..=reach).all(|dz| {
                    let state = region.get(x + dx, y + up, z + dz);
                    region.blocks.is_air(state) || region.blocks.is_leaves(state)
                })
            })
        })
    }

    /// One cap block showing its skin on the named sides.
    fn skin(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos, faces: &[(&str, bool)]) {
        let region = &mut *placer.region;
        if region.blocks.is_opaque(region.get(x, y, z)) {
            return;
        }
        if let Some(mut state) = self.cap.sample(region, placer.random, x, y, z) {
            for (name, shown) in faces {
                state = region
                    .blocks
                    .with(state, name, if *shown { "true" } else { "false" });
            }
            region.set(x, y, z, state);
        }
    }

    /// A flat plate without corners.
    fn brown_cap(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos, height: i32) {
        let r = self.radius;
        for dx in -r..=r {
            for dz in -r..=r {
                let (edge_x, edge_z) = (dx.abs() == r, dz.abs() == r);
                if edge_x && edge_z {
                    continue;
                }
                let faces = [
                    ("west", dx == -r || edge_z && dx == 1 - r),
                    ("east", dx == r || edge_z && dx == r - 1),
                    ("north", dz == -r || edge_x && dz == 1 - r),
                    ("south", dz == r || edge_x && dz == r - 1),
                ];
                self.skin(placer, (x + dx, y + height, z + dz), &faces);
            }
        }
    }

    /// A dome: three open rings under a smaller lid.
    fn red_cap(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos, height: i32) {
        for up in height - 3..=height {
            let r = if up < height {
                self.radius
            } else {
                self.radius - 1
            };
            let inner = self.radius - 2;
            for dx in -r..=r {
                for dz in -r..=r {
                    if up < height && (dx.abs() == r) == (dz.abs() == r) {
                        continue;
                    }
                    let faces = [
                        ("up", up >= height - 1),
                        ("west", dx < -inner),
                        ("east", dx > inner),
                        ("north", dz < -inner),
                        ("south", dz > inner),
                    ];
                    self.skin(placer, (x + dx, y + up, z + dz), &faces);
                }
            }
        }
    }
}

/// A bamboo stalk, sometimes on a disk of podzol.
#[derive(Debug)]
pub struct Bamboo {
    plants: Arc<Plants>,
    podzol_chance: f32,
    podzol: State,
    podzol_replaces: StateSet,
    trunk: State,
    /// The three blocks of the tip, from the top down.
    tip: [State; 3],
}

impl Bamboo {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let blocks = loader.blocks;
        let block = |key: &str| blocks.parse(&Value::from(format!("minecraft:{key}")));
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            podzol_chance: float_or(value, "probability", 0.0)?,
            podzol: block("podzol")?,
            podzol_replaces: blocks.tag("minecraft:beneath_bamboo_podzol_replaceable"),
            trunk: block("bamboo[age=1,leaves=none,stage=0]")?,
            tip: [
                block("bamboo[age=1,leaves=large,stage=1]")?,
                block("bamboo[age=1,leaves=large,stage=0]")?,
                block("bamboo[age=1,leaves=small,stage=0]")?,
            ],
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        if !region.contains(x, y, z) || !region.blocks.is_air(region.get(x, y, z)) {
            return false;
        }
        if !self.plants.survives(region, self.trunk, x, y, z) {
            return false;
        }
        let height = random.next_int_bounded(12) + 5;
        if random.next_float() < self.podzol_chance {
            let r = random.next_int_bounded(4) + 1;
            for dx in -r..=r {
                for dz in -r..=r {
                    if dx * dx + dz * dz > r * r {
                        continue;
                    }
                    let (x, z) = (x + dx, z + dz);
                    let y = region.height(HeightmapKind::WorldSurface, x, z) - 1;
                    if self.podzol_replaces.contains(region.get(x, y, z)) {
                        region.set(x, y, z, self.podzol);
                    }
                }
            }
        }
        let mut top = y;
        while top < y + height && top < MAX_Y && region.blocks.is_air(region.get(x, top, z)) {
            region.set(x, top, z, self.trunk);
            top += 1;
        }
        if top - y >= 3 {
            for (down, state) in self.tip.iter().enumerate() {
                let y = top - down as i32;
                if region.blocks.is_air(region.get(x, y, z)) || down > 0 {
                    region.set(x, y, z, *state);
                }
            }
        }
        true
    }
}

/// Coral shapes; every block of them is a placed feature.
#[derive(Debug)]
pub enum Coral {
    /// A short trunk with two to four branches.
    Tree(Box<Placed>),
    /// Two or three arms reaching the same way.
    Claw(Box<Placed>),
}

impl Coral {
    pub fn place(&self, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
        match self {
            Self::Tree(block) => tree(block, placer, at),
            Self::Claw(block) => claw(block, placer, at),
        }
    }
}

fn tree(block: &Placed, placer: &mut Placer<'_, '_>, (x, mut y, z): Pos) -> bool {
    for _ in 0..placer.random.next_int_bounded(3) + 1 {
        if !block.place(placer, x, y, z) {
            return true;
        }
        y += 1;
    }
    let branches = placer.random.next_int_bounded(3) + 2;
    let mut ways = SIDES;
    shuffle(&mut ways, placer.random);
    for (dx, dz) in ways.into_iter().take(branches as usize) {
        let (mut x, mut y, mut z) = (x + dx, y, z + dz);
        let length = placer.random.next_int_bounded(5) + 2;
        let mut straight = 0;
        for n in 0..length {
            if !block.place(placer, x, y, z) {
                break;
            }
            straight += 1;
            y += 1;
            if n == 0 || straight >= 2 && placer.random.next_float() < 0.25 {
                x += dx;
                z += dz;
                straight = 0;
            }
        }
    }
    true
}

fn claw(block: &Placed, placer: &mut Placer<'_, '_>, at: Pos) -> bool {
    if !block.place(placer, at.0, at.1, at.2) {
        return false;
    }
    let facing = placer.random.next_int_bounded(4) as usize % 4;
    let arms = placer.random.next_int_bounded(2) + 2;
    let mut ways = [facing, (facing + 1) % 4, (facing + 3) % 4];
    shuffle(&mut ways, placer.random);
    let ahead = SIDES[facing];
    for way in ways.into_iter().take(arms as usize) {
        let first = placer.random.next_int_bounded(2) + 1;
        let (dx, dz) = SIDES[way];
        let mut at = (at.0 + dx, at.1, at.2 + dz);
        // The middle arm starts forward, the others go out or up first.
        let (step, length) = if way == facing {
            ((dx, 0, dz), placer.random.next_int_bounded(3) + 2)
        } else {
            at.1 += 1;
            let out = placer.random.next_int_bounded(2) == 0;
            let step = if out { (dx, 0, dz) } else { (0, 1, 0) };
            (step, placer.random.next_int_bounded(3) + 3)
        };
        for _ in 0..first {
            if !block.place(placer, at.0, at.1, at.2) {
                break;
            }
            at = (at.0 + step.0, at.1 + step.1, at.2 + step.2);
        }
        at = (at.0 - step.0, at.1 - step.1 + 1, at.2 - step.2);
        for _ in 0..length {
            at = (at.0 + ahead.0, at.1, at.2 + ahead.1);
            if !block.place(placer, at.0, at.1, at.2) {
                break;
            }
            if placer.random.next_float() < 0.25 {
                at.1 += 1;
            }
        }
    }
    true
}
