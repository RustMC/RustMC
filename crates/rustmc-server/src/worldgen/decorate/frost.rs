//! Snow and ice: the frozen top layer, icebergs, blue ice and ice spikes.
//!
//! Why: cold biomes get their look in the last steps of decoration.
//! Done: `freeze_top_layer` with temperatures that fall with height and the
//! warm patches of frozen oceans, `iceberg`, `blue_ice` and `spike`. The sea
//! level comes from the official noise settings.
//! TODO: block light; water near a light source freezes as well.
//!
//! Sources: minecraft.wiki `Biome` (temperature), `Snow`, `Ice`, `Iceberg`,
//! `Ice Spikes`, `Blue Ice`.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use serde_json::Value;

use super::feature::{Climate, Placer, Pos};
use super::plants::Plants;
use super::predicate::Predicate;
use super::provider::{Loader, need};
use super::simplex;
use crate::vanilla::feature::HeightmapKind;
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::{MAX_Y, MIN_Y};
use crate::worldgen::{Region, State};

/// Below this temperature it snows and water freezes.
const FREEZING: f32 = 0.15;
/// The air gets colder from this many blocks above the sea level.
const COLD_AIR_ABOVE_SEA: i32 = 17;

fn named(loader: &Loader<'_>, name: &str) -> Result<State, String> {
    loader
        .blocks
        .parse(&Value::from(format!("minecraft:{name}")))
}

/// More than height ever takes from a temperature: 0.05 per 40 blocks.
const MOST_COOLING: f32 = 0.35;

impl Climate {
    /// Whether any height or place of the biome can be cold enough.
    fn may_freeze(&self) -> bool {
        self.frozen || self.temperature < FREEZING + MOST_COOLING
    }
}

/// The temperature at a block position.
fn temperature(climate: Climate, sea_level: i32, (x, y, z): Pos) -> f32 {
    let mut base = climate.temperature;
    let at = |scale: f64| (f64::from(x) * scale, f64::from(z) * scale);
    if climate.frozen {
        let (a, b) = at(0.05);
        let (c, d) = at(0.2);
        if simplex::frozen(a, b) * 7.0 + simplex::biome_info(c, d) < 0.3 {
            let (a, b) = at(0.09);
            if simplex::biome_info(a, b) < 0.8 {
                base = 0.2;
            }
        }
    }
    let cold_air = sea_level + COLD_AIR_ABOVE_SEA;
    if y > cold_air {
        let (a, b) = at(0.125);
        let ripple = simplex::temperature(a, b) as f32 * 8.0;
        base -= (ripple + (y - cold_air) as f32) * 0.05 / 40.0;
    }
    base
}

/// Snow on the ground and ice on water of one chunk.
#[derive(Debug)]
pub struct FreezeTopLayer {
    plants: Arc<Plants>,
    ice: State,
    snow: State,
    water: State,
    sea_level: i32,
}

impl FreezeTopLayer {
    pub fn new(loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            plants: Arc::clone(&loader.plants),
            ice: named(loader, "ice")?,
            snow: named(loader, "snow")?,
            water: named(loader, "water")?,
            sea_level: loader.sea_level()?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x0, _, z0): Pos) -> bool {
        for dz in 0..16 {
            for dx in 0..16 {
                let (x, z) = (x0 + dx, z0 + dz);
                let y = placer.region.height(HeightmapKind::MotionBlocking, x, z);
                let climate = placer
                    .biome(x, y, z)
                    .and_then(|biome| placer.climates.get(usize::from(biome)).copied());
                let Some(climate) = climate.filter(|climate| climate.may_freeze()) else {
                    continue;
                };
                let region = &mut *placer.region;
                let blocks = region.blocks;
                if region.get(x, y - 1, z) == self.water
                    && temperature(climate, self.sea_level, (x, y - 1, z)) < FREEZING
                {
                    region.set(x, y - 1, z, self.ice);
                }
                if climate.precipitation
                    && y < MAX_Y
                    && blocks.is_air(region.get(x, y, z))
                    && temperature(climate, self.sea_level, (x, y, z)) < FREEZING
                    && self.plants.survives(region, self.snow, x, y, z)
                {
                    region.set(x, y, z, self.snow);
                    let ground = region.get(x, y - 1, z);
                    let covered = blocks.with(ground, "snowy", "true");
                    region.set(x, y - 1, z, covered);
                }
            }
        }
        true
    }
}

/// Blue ice growing on packed ice under water.
#[derive(Debug)]
pub struct BlueIce {
    blue: State,
    packed: State,
    replaceable: StateSet,
    sea_level: i32,
}

impl BlueIce {
    pub fn new(loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            blue: named(loader, "blue_ice")?,
            packed: named(loader, "packed_ice")?,
            sea_level: loader.sea_level()?,
            replaceable: loader.states(|state| {
                loader.blocks.is_air(state)
                    || matches!(
                        loader.blocks.name(state),
                        "minecraft:water" | "minecraft:packed_ice" | "minecraft:ice"
                    )
            }),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        /// Attempts to grow the patch.
        const ATTEMPTS: i32 = 200;
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        let touches = |region: &Region<'_>, (x, y, z): Pos, state: State, below: bool| {
            Direction::ALL.into_iter().any(|way| {
                let (x, y, z) = way.offset(x, y, z);
                (below || way != Direction::Down) && region.get(x, y, z) == state
            })
        };
        let wet = |y: i32| region.blocks.has_water(region.get(x, y, z));
        if y > self.sea_level - 1
            || !(wet(y) || wet(y - 1))
            || !touches(region, (x, y, z), self.packed, false)
        {
            return false;
        }
        region.set(x, y, z, self.blue);
        for _ in 0..ATTEMPTS {
            let up = random.next_int_bounded(5) - random.next_int_bounded(6);
            let reach = if up < 2 { 3 + up / 2 } else { 3 };
            if reach < 1 {
                continue;
            }
            let dx = random.next_int_bounded(reach) - random.next_int_bounded(reach);
            let dz = random.next_int_bounded(reach) - random.next_int_bounded(reach);
            let at = (x + dx, y + up, z + dz);
            if self.replaceable.contains(region.get(at.0, at.1, at.2))
                && touches(region, at, self.blue, true)
            {
                region.set(at.0, at.1, at.2, self.blue);
            }
        }
        true
    }
}

/// A tall or squat spike of packed ice with roots below.
#[derive(Debug)]
pub struct IceSpike {
    state: State,
    ground: Predicate,
    replaceable: Predicate,
}

impl IceSpike {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            state: loader.blocks.parse(need(value, "state")?)?,
            ground: Predicate::parse(need(value, "can_place_on")?, loader)?,
            replaceable: Predicate::parse(need(value, "can_replace")?, loader)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, mut y, z): Pos) -> bool {
        /// Roots never reach below this height.
        const LOWEST_ROOT: i32 = 50;
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        while y > MIN_Y + 2 && region.blocks.is_air(region.get(x, y, z)) {
            y -= 1;
        }
        if !self.ground.test(region, x, y, z) {
            return false;
        }
        y += random.next_int_bounded(4);
        let height = random.next_int_bounded(4) + 7;
        let width = height / 4 + random.next_int_bounded(2);
        if width > 1 && random.next_int_bounded(60) == 0 {
            y += 10 + random.next_int_bounded(30);
        }
        let fill = |region: &mut Region<'_>, (x, y, z): Pos| {
            if region.blocks.is_air(region.get(x, y, z)) || self.replaceable.test(region, x, y, z) {
                region.set(x, y, z, self.state);
            }
        };
        for up in 0..height {
            let radius = (1.0 - up as f32 / height as f32) * width as f32;
            let reach = radius.ceil() as i32;
            for dx in -reach..=reach {
                let a = dx.abs() as f32 - 0.25;
                for dz in -reach..=reach {
                    let b = dz.abs() as f32 - 0.25;
                    let inside = dx == 0 && dz == 0 || a * a + b * b <= radius * radius;
                    let rim = dx.abs() == reach || dz.abs() == reach;
                    if !inside || rim && random.next_float() > 0.75 {
                        continue;
                    }
                    fill(region, (x + dx, y + up, z + dz));
                    if up != 0 && reach > 1 {
                        fill(region, (x + dx, y - up, z + dz));
                    }
                }
            }
        }
        let reach = (width - 1).clamp(0, 1);
        for dx in -reach..=reach {
            for dz in -reach..=reach {
                let mut y = y - 1;
                let mut run = if dx.abs() == 1 && dz.abs() == 1 {
                    random.next_int_bounded(5)
                } else {
                    LOWEST_ROOT
                };
                while y > LOWEST_ROOT {
                    let (x, z) = (x + dx, z + dz);
                    let old = region.get(x, y, z);
                    if !region.blocks.is_air(old)
                        && old != self.state
                        && !self.replaceable.test(region, x, y, z)
                    {
                        break;
                    }
                    region.set(x, y, z, self.state);
                    y -= 1;
                    run -= 1;
                    if run <= 0 {
                        y -= random.next_int_bounded(5) + 1;
                        run = random.next_int_bounded(5);
                    }
                }
            }
        }
        true
    }
}

/// An iceberg floating at sea level.
#[derive(Debug)]
pub struct Iceberg {
    state: State,
    snow: State,
    water: State,
    replaceable: StateSet,
    ice: StateSet,
    sea_level: i32,
}

/// The random proportions of one iceberg.
struct Shape {
    at: Pos,
    /// A long, flat berg instead of a round one.
    long: bool,
    snowy: bool,
    angle: f64,
    /// Half length and half width of a long berg.
    length: i32,
    width: i32,
    /// Radius at the water line.
    radius: i32,
}

/// Where a block is relative to an ellipse turned by an angle; negative
/// inside.
fn ellipse(x: i32, z: i32, length: i32, width: i32, angle: f64) -> f64 {
    if length == 0 || width == 0 {
        return f64::INFINITY;
    }
    let (x, z) = (f64::from(x), f64::from(z));
    let along = x * angle.cos() - z * angle.sin();
    let across = x * angle.sin() + z * angle.cos();
    (along / f64::from(length)).powi(2) + (across / f64::from(width)).powi(2) - 1.0
}

fn round_radius(random: &mut DecorationRandom, y: i32, height: i32, radius: i32) -> i32 {
    let curve = 3.5 - random.next_float();
    let mut size = (1.0 - (y * y) as f32 / (height as f32 * curve)) * radius as f32;
    if height > 15 + random.next_int_bounded(5) {
        let y = if y < 3 + random.next_int_bounded(6) {
            y / 2
        } else {
            y
        };
        size = (1.0 - y as f32 / (height as f32 * curve * 0.4)) * radius as f32;
    }
    (size / 2.0).ceil() as i32
}

fn long_radius(y: i32, height: i32, radius: i32) -> i32 {
    let size = (1.0 - (y * y) as f32 / height as f32) * radius as f32;
    (size / 2.0).ceil() as i32
}

fn steep_radius(random: &mut DecorationRandom, y: i32, height: i32, radius: i32) -> i32 {
    let curve = 1.0 + random.next_float() / 2.0;
    let size = (1.0 - y as f32 / (height as f32 * curve)) * radius as f32;
    (size / 2.0).ceil() as i32
}

impl Iceberg {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let blocks = loader.blocks;
        Ok(Self {
            state: blocks.parse(need(value, "state")?)?,
            snow: named(loader, "snow_block")?,
            water: named(loader, "water")?,
            sea_level: loader.sea_level()?,
            replaceable: loader.states(|state| {
                blocks.is_air(state)
                    || matches!(
                        blocks.name(state),
                        "minecraft:snow_block" | "minecraft:ice" | "minecraft:water"
                    )
            }),
            ice: blocks.states_of(&[
                "minecraft:packed_ice",
                "minecraft:snow_block",
                "minecraft:blue_ice",
            ]),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, _, z): Pos) -> bool {
        /// Half the width of the square a round berg is drawn in.
        const ROUND_REACH: i32 = 11;
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        let snowy = random.next_double() > 0.7;
        let angle = random.next_double() * TAU;
        let length = 11 - random.next_int_bounded(5);
        let width = 3 + random.next_int_bounded(3);
        let long = random.next_double() > 0.7;
        let mut height = if long {
            random.next_int_bounded(6) + 6
        } else {
            random.next_int_bounded(15) + 3
        };
        if !long && random.next_double() > 0.9 {
            height += random.next_int_bounded(19) + 7;
        }
        let depth = (height + random.next_int_bounded(11)).min(18);
        let radius = (height + random.next_int_bounded(7) - random.next_int_bounded(5)).min(11);
        let reach = if long { length } else { ROUND_REACH };
        let shape = Shape {
            at: (x, self.sea_level, z),
            long,
            snowy,
            angle,
            length,
            width,
            radius,
        };
        for dx in -reach..reach {
            for dz in -reach..reach {
                for dy in 0..height {
                    let size = if long {
                        long_radius(dy, height, radius)
                    } else {
                        round_radius(random, dy, height, radius)
                    };
                    if long || dx < size {
                        self.block(region, random, &shape, (dx, dy, dz), (height, size, reach));
                    }
                }
            }
        }
        self.smooth(region, &shape, height);
        for dx in -reach..reach {
            for dz in -reach..reach {
                for dy in (1 - depth..=-1).rev() {
                    let side = if long {
                        let narrowing = 1.0 - (dy * dy) as f32 / (depth as f32 * 8.0);
                        (reach as f32 * narrowing).ceil() as i32
                    } else {
                        reach
                    };
                    let size = steep_radius(random, -dy, depth, radius);
                    if dx < size {
                        self.block(region, random, &shape, (dx, dy, dz), (depth, size, side));
                    }
                }
            }
        }
        let cut = random.next_double() > if long { 0.1 } else { 0.7 };
        if cut {
            self.cut(region, random, &shape, height);
        }
        true
    }

    fn block(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        shape: &Shape,
        (dx, dy, dz): Pos,
        (height, size, reach): (i32, i32, i32),
    ) {
        let outside = if shape.long {
            // The top three rows get narrower.
            let width = if dy > 0 && height - dy <= 3 {
                shape.width - (4 - (height - dy))
            } else {
                shape.width
            };
            ellipse(dx, dz, reach, width, shape.angle)
        } else {
            let rough = 10.0 * random.next_float().clamp(0.2, 0.8) / size as f32;
            f64::from(rough) + f64::from(dx * dx + dz * dz) - f64::from(size * size)
        };
        if outside >= 0.0 {
            return;
        }
        let rim = if shape.long {
            -0.5
        } else {
            f64::from(-6 - random.next_int_bounded(3))
        };
        if outside > rim && random.next_double() > 0.9 {
            return;
        }
        let (x, y, z) = (shape.at.0 + dx, shape.at.1 + dy, shape.at.2 + dz);
        let old = region.get(x, y, z);
        if !self.replaceable.contains(old) {
            return;
        }
        let from_top = height - dy;
        let allowed = !shape.long || random.next_double() > 0.05;
        let part = if shape.long { 3 } else { 2 };
        let snow = shape.snowy
            && old != self.water
            && f64::from(from_top)
                <= f64::from(random.next_int_bounded((height / part).max(1)))
                    + f64::from(height) * 0.6
            && allowed;
        region.set(x, y, z, if snow { self.snow } else { self.state });
    }

    /// Takes away blocks that hang free or stick out.
    fn smooth(&self, region: &mut Region<'_>, shape: &Shape, height: i32) {
        let reach = if shape.long {
            shape.length
        } else {
            shape.radius / 2
        };
        let air = crate::worldgen::blocks::AIR;
        for dx in -reach..=reach {
            for dz in -reach..=reach {
                for dy in 0..=height {
                    let (x, y, z) = (shape.at.0 + dx, shape.at.1 + dy, shape.at.2 + dz);
                    if !self.ice.contains(region.get(x, y, z)) {
                        continue;
                    }
                    if region.blocks.is_air(region.get(x, y - 1, z)) {
                        region.set(x, y, z, air);
                        region.set(x, y + 1, z, air);
                        continue;
                    }
                    let open = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                        .iter()
                        .filter(|(dx, dz)| !self.ice.contains(region.get(x + dx, y, z + dz)))
                        .count();
                    if open >= 3 {
                        region.set(x, y, z, air);
                    }
                }
            }
        }
    }

    /// Cuts a channel through the berg.
    fn cut(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        shape: &Shape,
        height: i32,
    ) {
        let radius = shape.radius;
        let side_x = if random.next_bool() { -1 } else { 1 };
        let side_z = if random.next_bool() { -1 } else { 1 };
        let mut offset = || {
            let mut away = random.next_int_bounded((radius / 2 - 2).max(1));
            if random.next_bool() {
                away = radius / 2 + 1 - random.next_int_bounded((radius - radius / 2 - 1).max(1));
            }
            away
        };
        let (mut dx, mut dz) = (offset(), offset());
        if shape.long {
            dx = random.next_int_bounded((shape.length - 5).max(1));
            dz = dx;
        }
        let center = (side_x * dx, side_z * dz);
        let angle = if shape.long {
            shape.angle + FRAC_PI_2
        } else {
            random.next_double() * TAU
        };
        for dy in 0..height - 3 {
            let size = round_radius(random, dy, height, radius);
            self.carve(region, shape, (size, dy, angle), center, false);
        }
        let mut dy = -1;
        while dy > random.next_int_bounded(5) - height {
            let size = steep_radius(random, -dy, height, radius);
            self.carve(region, shape, (size, dy, angle), center, true);
            dy -= 1;
        }
    }

    fn carve(
        &self,
        region: &mut Region<'_>,
        shape: &Shape,
        (size, dy, angle): (i32, i32, f64),
        center: (i32, i32),
        under_water: bool,
    ) {
        let length = size + 1 + shape.length / 3;
        let width = (size - 3).min(3) + shape.width / 2 - 1;
        for dx in -length..length {
            for dz in -length..length {
                if ellipse(dx - center.0, dz - center.1, length, width, angle) >= 0.0 {
                    continue;
                }
                let (x, y, z) = (shape.at.0 + dx, shape.at.1 + dy, shape.at.2 + dz);
                if self.ice.contains(region.get(x, y, z)) {
                    let new = if under_water {
                        self.water
                    } else {
                        crate::worldgen::blocks::AIR
                    };
                    region.set(x, y, z, new);
                }
            }
        }
    }
}
