//! Pointed dripstone, sulfur spikes, their clusters and the huge pillars.
//!
//! Why: dripstone and sulfur caves are made of these three shapes, which all
//! measure the gap between floor and ceiling first.
//! Done: `speleothem`, `speleothem_cluster` and `large_dripstone` with the
//! documented settings. Not done: `placement_options`, which no Overworld
//! feature writes.
//!
//! Sources: minecraft.wiki `Dripstone Cluster`, `Large Dripstone`, `Pointed
//! Dripstone`, `Configured feature`.

use std::f64::consts::{PI, TAU};

use serde_json::Value;

use super::feature::{Placer, Pos};
use super::plants::SIDES;
use super::provider::{FloatProvider, IntProvider, Loader, between, float_or, int, int_or, need};
use crate::vanilla::feature::HeightmapKind;
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::MAX_Y;
use crate::worldgen::{BlockTable, Region, State};

/// Air or water, where dripstone can grow.
fn is_open(blocks: &BlockTable, state: State) -> bool {
    blocks.is_air(state) || blocks.is_liquid(state) && blocks.has_water(state)
}

/// The first blocks above and below an open position that are not open,
/// looking at most `range` blocks each way.
fn gap(region: &Region<'_>, (x, y, z): Pos, range: i32) -> (Option<i32>, Option<i32>) {
    let closed =
        |y: &i32| region.contains(x, *y, z) && !is_open(region.blocks, region.get(x, *y, z));
    (
        (1..range).map(|n| y + n).find(closed),
        (1..range).map(|n| y - n).find(closed),
    )
}

/// The thickness names of a spike, in the index order of [`Spikes`].
const THICKNESS: [&str; 5] = ["tip_merge", "tip", "frustum", "middle", "base"];
const TIP_MERGE: usize = 0;
const TIP: usize = 1;
const FRUSTUM: usize = 2;
const MIDDLE: usize = 3;
const BASE: usize = 4;

/// The blocks a kind of speleothem consists of.
#[derive(Debug)]
struct Spikes {
    base: State,
    /// Spike states by thickness, direction (down, up) and water (dry, wet).
    pointed: [[[State; 2]; 2]; 5],
    replaceable: StateSet,
    /// What a spike can hang from or stand on.
    anchor: StateSet,
}

impl Spikes {
    fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let blocks = loader.blocks;
        let base = blocks.parse(need(value, "base_block")?)?;
        let pointed = blocks.parse(need(value, "pointed_block")?)?;
        let replaceable = blocks.holder_set(need(value, "replaceable_blocks")?);
        Ok(Self {
            base,
            pointed: THICKNESS.map(|thickness| {
                ["down", "up"].map(|way| {
                    ["false", "true"].map(|wet| {
                        let state = blocks.with(pointed, "thickness", thickness);
                        let state = blocks.with(state, "vertical_direction", way);
                        blocks.with(state, "waterlogged", wet)
                    })
                })
            }),
            anchor: loader
                .states(|state| replaceable.contains(state) || blocks.same_block(state, base)),
            replaceable,
        })
    }

    /// Turns a block into the base block if it may be.
    fn harden(&self, region: &mut Region<'_>, (x, y, z): Pos) -> bool {
        self.replaceable.contains(region.get(x, y, z)) && region.set(x, y, z, self.base)
    }

    /// A spike of `length` blocks growing up (1) or down (-1) from `at`.
    fn grow(&self, region: &mut Region<'_>, (x, y, z): Pos, up: i32, length: i32, merged: bool) {
        if !self.anchor.contains(region.get(x, y - up, z)) {
            return;
        }
        for n in 0..length {
            let thickness = match length - 1 - n {
                0 if merged => TIP_MERGE,
                0 => TIP,
                1 => FRUSTUM,
                _ if n == 0 => BASE,
                _ => MIDDLE,
            };
            let y = y + up * n;
            let wet = usize::from(region.blocks.has_water(region.get(x, y, z)));
            region.set(x, y, z, self.pointed[thickness][usize::from(up > 0)][wet]);
        }
    }
}

/// One spike on a floor or ceiling, with a little of its block around it.
#[derive(Debug)]
pub struct Speleothem {
    spikes: Spikes,
    taller: f32,
    spread: f32,
    second: f32,
    third: f32,
}

impl Speleothem {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Ok(Self {
            spikes: Spikes::parse(value, loader)?,
            taller: float_or(value, "chance_of_taller_generation", 0.2)?,
            spread: float_or(value, "chance_of_directional_spread", 0.7)?,
            second: float_or(value, "chance_of_spread_radius2", 0.5)?,
            third: float_or(value, "chance_of_spread_radius3", 0.5)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        if !region.contains(x, y, z) || !is_open(region.blocks, region.get(x, y, z)) {
            return false;
        }
        let above = self.spikes.anchor.contains(region.get(x, y + 1, z));
        let below = self.spikes.anchor.contains(region.get(x, y - 1, z));
        let up = match (above, below) {
            (true, true) => {
                if random.next_bool() {
                    -1
                } else {
                    1
                }
            }
            (true, false) => -1,
            (false, true) => 1,
            (false, false) => return false,
        };
        self.surround(region, random, (x, y - up, z));
        let tall =
            random.next_float() < self.taller && is_open(region.blocks, region.get(x, y + up, z));
        self.spikes
            .grow(region, (x, y, z), up, 1 + i32::from(tall), false);
        true
    }

    fn surround(&self, region: &mut Region<'_>, random: &mut DecorationRandom, at: Pos) {
        self.spikes.harden(region, at);
        for (dx, dz) in SIDES {
            if random.next_float() > self.spread {
                continue;
            }
            let mut next = (at.0 + dx, at.1, at.2 + dz);
            self.spikes.harden(region, next);
            for chance in [self.second, self.third] {
                if random.next_float() > chance {
                    break;
                }
                let way = Direction::ALL[random.next_int_bounded(6) as usize % 6];
                next = way.offset(next.0, next.1, next.2);
                self.spikes.harden(region, next);
            }
        }
    }
}

/// A field of spikes on floor and ceiling, taller toward its centre.
#[derive(Debug)]
pub struct SpeleothemCluster {
    spikes: Spikes,
    water: State,
    /// Walls that may hold a small pool.
    stone: StateSet,
    range: i32,
    height: IntProvider,
    radius: IntProvider,
    thickness: IntProvider,
    density: FloatProvider,
    wetness: FloatProvider,
    height_difference: i32,
    height_deviation: f32,
    edge_chance: f32,
    edge_distance: f32,
    center_distance: f32,
}

/// Maps `value` from `0..=end` onto `from..=to`, held at the ends.
fn ramp(value: f32, end: f32, from: f32, to: f32) -> f32 {
    from + (value / end.max(1.0)).clamp(0.0, 1.0) * (to - from)
}

impl SpeleothemCluster {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let real = |key: &str| int(value, key).map(|number| number as f32);
        Ok(Self {
            spikes: Spikes::parse(value, loader)?,
            water: loader.blocks.parse(&Value::from("minecraft:water"))?,
            stone: loader.blocks.tag("minecraft:base_stone_overworld"),
            range: int(value, "floor_to_ceiling_search_range")?,
            height: IntProvider::parse(need(value, "height")?)?,
            radius: IntProvider::parse(need(value, "radius")?)?,
            thickness: IntProvider::parse(need(value, "speleothem_block_layer_thickness")?)?,
            density: FloatProvider::parse(need(value, "density")?)?,
            wetness: FloatProvider::parse(need(value, "wetness")?)?,
            height_difference: int(value, "max_stalagmite_stalactite_height_diff")?,
            height_deviation: real("height_deviation")?,
            edge_chance: float_or(
                value,
                "chance_of_speleothem_at_max_distance_from_center",
                0.0,
            )?,
            edge_distance: real("max_distance_from_edge_affecting_chance_of_speleothem")?,
            center_distance: real("max_distance_from_center_affecting_height_bias")?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        if !region.contains(x, y, z) || !is_open(region.blocks, region.get(x, y, z)) {
            return false;
        }
        let height = self.height.sample(random);
        let wetness = self.wetness.sample(random);
        let density = self.density.sample(random);
        let rx = self.radius.sample(random);
        let rz = self.radius.sample(random);
        for dx in -rx..=rx {
            for dz in -rz..=rz {
                let from_edge = (rx - dx.abs()).min(rz - dz.abs()) as f32;
                let spot = Spot {
                    at: (x + dx, y, z + dz),
                    from_center: (dx.abs() + dz.abs()) as f32,
                    chance: f64::from(ramp(from_edge, self.edge_distance, self.edge_chance, 1.0)),
                    height,
                    wetness,
                    density,
                };
                self.column(region, random, &spot);
            }
        }
        true
    }

    fn column(&self, region: &mut Region<'_>, random: &mut DecorationRandom, spot: &Spot) {
        let (x, y, z) = spot.at;
        if !region.contains(x, y, z) || !is_open(region.blocks, region.get(x, y, z)) {
            return;
        }
        let (ceiling, mut floor) = gap(region, spot.at, self.range);
        if ceiling.is_none() && floor.is_none() {
            return;
        }
        if random.next_float() < spot.wetness
            && let Some(y) = floor
            && self.holds_pool(region, (x, y, z))
        {
            region.set(x, y, z, self.water);
            floor = Some(y - 1);
        }
        let lava = |region: &Region<'_>, y: i32| region.blocks.has_lava(region.get(x, y, z));
        let mut hanging = 0;
        if random.next_double() < spot.chance
            && let Some(top) = ceiling
            && !lava(region, top)
        {
            let layers = self.thickness.sample(random);
            self.layer(region, (x, top, z), 1, layers);
            let room = floor.map_or(spot.height, |floor| spot.height.min(top - floor));
            hanging = self.spike_height(random, spot, room);
        }
        let mut standing = 0;
        if random.next_double() < spot.chance
            && let Some(bottom) = floor
            && !lava(region, bottom)
        {
            let layers = self.thickness.sample(random);
            self.layer(region, (x, bottom, z), -1, layers);
            standing = if ceiling.is_some() {
                let difference = self.height_difference;
                (hanging + between(random, -difference, difference)).max(0)
            } else {
                self.spike_height(random, spot, spot.height)
            };
        }
        let mut full = false;
        if let (Some(top), Some(bottom)) = (ceiling, floor) {
            if top - hanging <= bottom + standing {
                // They would cross: meet somewhere between instead.
                let low = (top - hanging).max(bottom + 1);
                let high = (bottom + standing).min(top - 1);
                let split = between(random, low, high + 1);
                hanging = top - split;
                standing = split - 1 - bottom;
            }
            full = hanging > 0 && standing > 0 && hanging + standing == top - bottom - 1;
        }
        // Drawn even where the spikes cannot meet.
        let meeting = random.next_bool() && full;
        if let Some(top) = ceiling {
            self.spikes
                .grow(region, (x, top - 1, z), -1, hanging, meeting);
        }
        if let Some(bottom) = floor {
            self.spikes
                .grow(region, (x, bottom + 1, z), 1, standing, meeting);
        }
    }

    /// The length of one spike: none when the density says so, else a normal
    /// draw around a mean that shrinks away from the centre.
    fn spike_height(&self, random: &mut DecorationRandom, spot: &Spot, most: i32) -> i32 {
        if random.next_float() > spot.density {
            return 0;
        }
        let most = most as f32;
        let mean = ramp(spot.from_center, self.center_distance, most / 2.0, 0.0);
        let height = mean + random.next_gaussian() as f32 * self.height_deviation;
        height.max(0.0).min(most) as i32
    }

    fn layer(&self, region: &mut Region<'_>, (x, y, z): Pos, up: i32, count: i32) {
        for n in 0..count {
            if !self.spikes.harden(region, (x, y + up * n, z)) {
                break;
            }
        }
    }

    fn holds_pool(&self, region: &Region<'_>, (x, y, z): Pos) -> bool {
        let blocks = region.blocks;
        let floor = region.get(x, y, z);
        if blocks.has_water(floor)
            || blocks.same_block(floor, self.spikes.base)
            || blocks.same_block(floor, self.spikes.pointed[TIP][0][0])
            || blocks.has_water(region.get(x, y + 1, z))
        {
            return false;
        }
        let holds = |state: State| self.stone.contains(state) || blocks.has_water(state);
        SIDES
            .iter()
            .all(|(dx, dz)| holds(region.get(x + dx, y, z + dz)))
            && holds(region.get(x, y - 1, z))
    }
}

/// One column of a cluster.
struct Spot {
    at: Pos,
    from_center: f32,
    chance: f64,
    height: i32,
    wetness: f32,
    density: f32,
}

/// A pillar or a pair of huge cones.
#[derive(Debug)]
pub struct LargeDripstone {
    base: State,
    replaceable: StateSet,
    range: i32,
    radius: IntProvider,
    height_scale: FloatProvider,
    radius_ratio: f32,
    stalactite_bluntness: FloatProvider,
    stalagmite_bluntness: FloatProvider,
    wind_speed: FloatProvider,
    min_radius_for_wind: i32,
    min_bluntness_for_wind: f32,
}

/// One cone: where its base is, which way it points and how it tapers.
struct Cone {
    root: Pos,
    /// 1 pointing up, -1 pointing down.
    up: i32,
    radius: i32,
    bluntness: f64,
    scale: f64,
}

/// Drift sideways per block of height.
struct Wind {
    from: i32,
    x: f64,
    z: f64,
}

/// The farthest the wind moves a block, to stay inside the region.
const MAX_WIND: i32 = 16;

impl Wind {
    fn shift(&self, (x, y, z): Pos) -> Pos {
        let height = f64::from(self.from - y);
        let drift = |speed: f64| ((speed * height).floor() as i32).clamp(-MAX_WIND, MAX_WIND);
        (x + drift(self.x), y, z + drift(self.z))
    }
}

/// Smallest gap a pillar needs.
const MIN_GAP: i32 = 4;

impl LargeDripstone {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let float = |key: &str| FloatProvider::parse(need(value, key)?);
        let base = match value.get("base_block") {
            Some(block) => loader.blocks.parse(block)?,
            None => loader
                .blocks
                .parse(&Value::from("minecraft:dripstone_block"))?,
        };
        Ok(Self {
            base,
            replaceable: loader.blocks.holder_set(need(value, "replaceable_blocks")?),
            range: int_or(value, "floor_to_ceiling_search_range", 30)?,
            radius: IntProvider::parse(need(value, "column_radius")?)?,
            height_scale: float("height_scale")?,
            radius_ratio: float_or(value, "max_column_radius_to_cave_height_ratio", 0.33)?,
            stalactite_bluntness: float("stalactite_bluntness")?,
            stalagmite_bluntness: float("stalagmite_bluntness")?,
            wind_speed: float("wind_speed")?,
            min_radius_for_wind: int(value, "min_radius_for_wind")?,
            min_bluntness_for_wind: float_or(value, "min_bluntness_for_wind", 0.0)?,
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, (x, y, z): Pos) -> bool {
        let region = &mut *placer.region;
        let random = &mut *placer.random;
        if !region.contains(x, y, z) || !is_open(region.blocks, region.get(x, y, z)) {
            return false;
        }
        let (Some(top), Some(bottom)) = gap(region, (x, y, z), self.range) else {
            return false;
        };
        let anchors = |region: &Region<'_>, y: i32| {
            let state = region.get(x, y, z);
            self.replaceable.contains(state) || state == self.base || region.blocks.has_lava(state)
        };
        let gap = top - bottom - 1;
        if gap < MIN_GAP || !anchors(region, top) || !anchors(region, bottom) {
            return false;
        }
        let (least, most) = self.radius.bounds();
        let widest = ((gap as f32 * self.radius_ratio) as i32).clamp(least, most);
        let radius = between(random, least, widest);
        let mut cone = |root: Pos, up: i32, bluntness: &FloatProvider| Cone {
            root,
            up,
            radius,
            bluntness: f64::from(bluntness.sample(random)),
            scale: f64::from(self.height_scale.sample(random)),
        };
        let mut hanging = cone((x, top - 1, z), -1, &self.stalactite_bluntness);
        let mut standing = cone((x, bottom + 1, z), 1, &self.stalagmite_bluntness);
        let bends = |cone: &Cone| {
            cone.radius >= self.min_radius_for_wind
                && cone.bluntness >= f64::from(self.min_bluntness_for_wind)
        };
        let wind = if bends(&hanging) && bends(&standing) {
            let speed = f64::from(self.wind_speed.sample(random));
            let angle = f64::from(random.next_float()) * PI;
            Wind {
                from: y,
                x: angle.cos() * speed,
                z: angle.sin() * speed,
            }
        } else {
            Wind {
                from: y,
                x: 0.0,
                z: 0.0,
            }
        };
        let hangs = hanging.embed(region, &wind);
        let stands = standing.embed(region, &wind);
        if hangs {
            self.build(region, random, &hanging, &wind);
        }
        if stands {
            self.build(region, random, &standing, &wind);
        }
        true
    }

    fn build(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        cone: &Cone,
        wind: &Wind,
    ) {
        let radius = cone.radius;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                let distance = f64::from(dx * dx + dz * dz).sqrt();
                if distance > f64::from(radius) {
                    continue;
                }
                let mut height = cone.height_at(distance);
                if height <= 0 {
                    continue;
                }
                // Some columns end early, so the cone is not smooth.
                if random.next_float() < 0.2 {
                    height = (height as f32 * (0.8 + random.next_float() * 0.2)) as i32;
                }
                let (x, z) = (cone.root.0 + dx, cone.root.2 + dz);
                let limit = if cone.up > 0 {
                    region.height(HeightmapKind::WorldSurfaceWg, x, z)
                } else {
                    MAX_Y
                };
                let mut started = false;
                for n in 0..height {
                    let y = cone.root.1 + cone.up * n;
                    if y >= limit {
                        break;
                    }
                    let (x, y, z) = wind.shift((x, y, z));
                    let state = region.get(x, y, z);
                    if is_hollow(region.blocks, state) {
                        started = true;
                        region.set(x, y, z, self.base);
                    } else if started && self.replaceable.contains(state) {
                        break;
                    }
                }
            }
        }
    }
}

fn is_hollow(blocks: &BlockTable, state: State) -> bool {
    blocks.is_air(state) || blocks.is_liquid(state)
}

impl Cone {
    /// Blocks above the base at a distance from the axis.
    fn height_at(&self, distance: f64) -> i32 {
        /// Where the profile curve is widest.
        const WIDEST: f64 = 0.384;
        let radius = f64::from(self.radius);
        let at = distance.max(self.bluntness) / radius * WIDEST;
        let curve = 0.75 * at.powf(4.0 / 3.0) - at.powf(2.0 / 3.0) - at.ln() / 3.0;
        ((self.scale * curve).max(0.0) / WIDEST * radius) as i32
    }

    /// Moves the base into the rock, narrowing the cone until it fits.
    fn embed(&mut self, region: &Region<'_>, wind: &Wind) -> bool {
        /// How far the base may sink at one width.
        const MAX_SINK: i32 = 10;
        while self.radius > 1 {
            let mut root = self.root;
            for _ in 0..self.height_at(0.0).min(MAX_SINK) {
                let state = region.get(root.0, root.1, root.2);
                if region.blocks.has_lava(state) {
                    return false;
                }
                if self.is_embedded(region, wind.shift(root)) {
                    self.root = root;
                    return true;
                }
                root.1 -= self.up;
            }
            self.radius /= 2;
        }
        false
    }

    /// Whether a ring of rock surrounds the base.
    fn is_embedded(&self, region: &Region<'_>, (x, y, z): Pos) -> bool {
        /// Blocks between two probes along the ring.
        const PROBE_STEP: f64 = 6.0;
        let radius = f64::from(self.radius);
        let rock = |x: i32, z: i32| {
            region.contains(x, y, z) && !is_hollow(region.blocks, region.get(x, y, z))
        };
        if !rock(x, z) {
            return false;
        }
        let mut angle = 0.0;
        while angle < TAU {
            let dx = (angle.cos() * radius) as i32;
            let dz = (angle.sin() * radius) as i32;
            if !rock(x + dx, z + dz) {
                return false;
            }
            angle += PROBE_STEP / radius;
        }
        true
    }
}
