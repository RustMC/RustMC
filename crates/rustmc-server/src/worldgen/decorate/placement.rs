//! Placed features: where in and around a chunk a feature is attempted.
//!
//! Why: the data describes positions as a chain of small steps, "twenty
//! times, somewhere in the square, on the surface". Each step is an enum
//! variant here and the chain is walked depth first, so nothing is allocated
//! and every draw happens in the order the game makes it.
//! Done: every modifier the Overworld biomes use. Not done: the draw order of
//! `cuboid` sizes (width, height, depth) is an assumption.
//!
//! Sources: the official 26.3 data files; minecraft.wiki `Placed feature`,
//! `Configured feature/int provider`.

use std::sync::Arc;

use serde_json::Value;

use super::feature::{Feature, Placer};
use super::predicate::Predicate;
use super::provider::{
    IntProvider, Loader, direction, float_or, int, int_or, kind, need, weighted,
};
use super::simplex;
use crate::vanilla::feature::HeightmapKind;
use crate::worldgen::chunk::{HEIGHT, MAX_Y, MIN_Y};

/// Blocks along one side of a chunk.
const CHUNK: i32 = 16;
/// How far an offset may move a position along each axis.
const MAX_OFFSET: i32 = 16;
/// The scale of the noise behind `noise_threshold_count`.
const THRESHOLD_NOISE_SCALE: f64 = 200.0;

/// One step of a placement chain.
#[derive(Debug)]
pub enum Modifier {
    Count(IntProvider),
    /// Keeps the position with this chance.
    Chance(f32),
    InSquare,
    Heightmap(HeightmapKind),
    Offset([IntProvider; 3]),
    HeightRange(IntProvider),
    Biome,
    Filter(Predicate),
    /// Keeps positions this far above the surface map, ends included.
    SurfaceRelative {
        map: HeightmapKind,
        min: i32,
        max: i32,
    },
    /// Keeps columns with at most this much water.
    WaterDepth(i32),
    Scan {
        step: i32,
        max_steps: i32,
        target: Predicate,
        allowed: Option<Predicate>,
    },
    NoiseThresholdCount {
        level: f64,
        below: i32,
        above: i32,
    },
    NoiseBasedCount {
        ratio: i32,
        factor: f64,
        offset: f64,
    },
    EveryLayer(IntProvider),
    Fixed(Vec<(i32, i32, i32)>),
    OneOf(Vec<Modifier>),
    Cuboid {
        xz: IntProvider,
        y: IntProvider,
        interior: bool,
        edges: bool,
    },
}

/// A height provider with its anchors resolved against the world.
fn height(value: &Value) -> Result<IntProvider, String> {
    let anchor = |value: &Value| -> Result<i32, String> {
        if let Some(number) = value.as_i64() {
            return i32::try_from(number).map_err(|_| "height out of range".to_owned());
        }
        if value.get("absolute").is_some() {
            int(value, "absolute")
        } else if value.get("above_bottom").is_some() {
            Ok(MIN_Y + int(value, "above_bottom")?)
        } else {
            Ok(MIN_Y + HEIGHT as i32 - 1 - int(value, "below_top")?)
        }
    };
    let Some(kind) = kind(value) else {
        return anchor(value).map(IntProvider::Constant);
    };
    let bounds = || -> Result<(i32, i32), String> {
        Ok((
            anchor(need(value, "min_inclusive")?)?,
            anchor(need(value, "max_inclusive")?)?,
        ))
    };
    Ok(match kind {
        "constant" => IntProvider::Constant(anchor(need(value, "value")?)?),
        "weighted_list" => {
            let (entries, total) = weighted(value, "distribution", height)?;
            IntProvider::Weighted { entries, total }
        }
        "uniform" | "trapezoid" | "very_biased_to_bottom" => {
            let (min, max) = bounds()?;
            if max < min {
                IntProvider::Constant(min)
            } else {
                match kind {
                    "uniform" => IntProvider::Uniform(min, max),
                    "trapezoid" => IntProvider::HeightTrapezoid {
                        min,
                        max,
                        plateau: int_or(value, "plateau", 0)?,
                    },
                    _ => IntProvider::VeryBiasedToBottom {
                        min,
                        max,
                        inner: int_or(value, "inner", 1)?,
                    },
                }
            }
        }
        other => return Err(format!("height provider {other}")),
    })
}

fn heightmap(value: &Value) -> Result<HeightmapKind, String> {
    let name = need(value, "heightmap")?.as_str().unwrap_or_default();
    HeightmapKind::parse(name).ok_or_else(|| format!("heightmap {name}"))
}

impl Modifier {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let provider = |key: &str| IntProvider::parse(need(value, key)?);
        let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(true);
        let real = |key: &str| value.get(key).and_then(Value::as_f64);
        Ok(match kind(value).ok_or("placement without a type")? {
            "count" => Self::Count(provider("count")?),
            "rarity_filter" => Self::Chance(1.0 / int(value, "chance")?.max(1) as f32),
            "random_chance" => Self::Chance(float_or(value, "chance", 0.0)?),
            "in_square" => Self::InSquare,
            "heightmap" => Self::Heightmap(heightmap(value)?),
            "offset" => Self::Offset([provider("x")?, provider("y")?, provider("z")?]),
            "random_offset" => {
                let (xz, y) = (provider("xz_spread")?, provider("y_spread")?);
                Self::Offset([xz.clone(), y, xz])
            }
            "height_range" => Self::HeightRange(height(need(value, "height")?)?),
            "biome" => Self::Biome,
            "block_predicate_filter" => {
                Self::Filter(Predicate::parse(need(value, "predicate")?, loader)?)
            }
            "surface_relative_threshold_filter" => Self::SurfaceRelative {
                map: heightmap(value)?,
                min: int_or(value, "min_inclusive", i32::MIN)?,
                max: int_or(value, "max_inclusive", i32::MAX)?,
            },
            "surface_water_depth_filter" => Self::WaterDepth(int(value, "max_water_depth")?),
            "environment_scan" => {
                let search = need(value, "direction_of_search")?;
                Self::Scan {
                    step: direction(search.as_str().unwrap_or_default())?
                        .unit_vector()
                        .1,
                    max_steps: int(value, "max_steps")?,
                    target: Predicate::parse(need(value, "target_condition")?, loader)?,
                    allowed: match value.get("allowed_search_condition") {
                        Some(allowed) => Some(Predicate::parse(allowed, loader)?),
                        None => None,
                    },
                }
            }
            "noise_threshold_count" => Self::NoiseThresholdCount {
                level: real("noise_level").ok_or("missing noise_level")?,
                below: int(value, "below_noise")?,
                above: int(value, "above_noise")?,
            },
            "noise_based_count" => Self::NoiseBasedCount {
                ratio: int(value, "noise_to_count_ratio")?,
                factor: real("noise_factor").ok_or("missing noise_factor")?,
                offset: real("noise_offset").unwrap_or(0.0),
            },
            "count_on_every_layer" => Self::EveryLayer(provider("count")?),
            "fixed_placement" => {
                let mut positions = Vec::new();
                for position in need(value, "positions")?
                    .as_array()
                    .ok_or("positions is not a list")?
                {
                    let axis = |index: usize| {
                        let number = position.get(index).and_then(Value::as_i64);
                        number
                            .and_then(|number| i32::try_from(number).ok())
                            .ok_or("bad position")
                    };
                    positions.push((axis(0)?, axis(1)?, axis(2)?));
                }
                Self::Fixed(positions)
            }
            "randomly_selected" => {
                let choices = chain(value.get("placements"), loader)?;
                if choices.is_empty() {
                    return Err("randomly_selected without placements".to_owned());
                }
                Self::OneOf(choices)
            }
            "cuboid" => Self::Cuboid {
                xz: provider("xz_size")?,
                y: provider("y_size")?,
                interior: flag("include_interior"),
                edges: flag("include_edges"),
            },
            other => return Err(format!("placement {other}")),
        })
    }
}

fn chain(value: Option<&Value>, loader: &Loader<'_>) -> Result<Vec<Modifier>, String> {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|entry| Modifier::parse(entry, loader))
        .collect()
}

/// A configured feature with its placement chain.
#[derive(Debug)]
pub struct Placed {
    pub feature: Arc<Feature>,
    pub modifiers: Vec<Modifier>,
}

impl Placed {
    /// Parses a placed feature given by id or inline. What this runtime
    /// cannot read becomes a feature that draws nothing, and is recorded.
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Self {
        let name = value.as_str().unwrap_or("an inline placed feature");
        let document = match value.as_str() {
            Some(id) => match loader.document("placed_feature", id) {
                Ok(document) => document,
                // A bare name may also be a configured feature.
                Err(_) => {
                    return Self {
                        feature: Feature::load(value, loader),
                        modifiers: Vec::new(),
                    };
                }
            },
            None => Arc::new(value.clone()),
        };
        let parsed = chain(document.get("placement"), loader).and_then(|modifiers| {
            Ok(Self {
                feature: Feature::load(need(&document, "feature")?, loader),
                modifiers,
            })
        });
        parsed.unwrap_or_else(|reason| Self {
            feature: Feature::unsupported(name, reason, loader),
            modifiers: Vec::new(),
        })
    }

    /// Attempts the feature from an origin; true when any attempt placed
    /// something.
    pub fn place(&self, placer: &mut Placer<'_, '_>, x: i32, y: i32, z: i32) -> bool {
        self.walk(placer, &self.modifiers, (x, y, z))
    }

    fn repeat(
        &self,
        placer: &mut Placer<'_, '_>,
        rest: &[Modifier],
        at: (i32, i32, i32),
        times: i32,
    ) -> bool {
        let mut any = false;
        for _ in 0..times {
            any |= self.walk(placer, rest, at);
        }
        any
    }

    fn walk(
        &self,
        placer: &mut Placer<'_, '_>,
        modifiers: &[Modifier],
        at: (i32, i32, i32),
    ) -> bool {
        let Some((modifier, rest)) = modifiers.split_first() else {
            return self.feature.place(placer, at.0, at.1, at.2);
        };
        self.step(placer, modifier, rest, at)
    }

    fn step(
        &self,
        placer: &mut Placer<'_, '_>,
        modifier: &Modifier,
        rest: &[Modifier],
        (x, y, z): (i32, i32, i32),
    ) -> bool {
        match modifier {
            Modifier::Count(count) => {
                let times = count.sample(placer.random);
                self.repeat(placer, rest, (x, y, z), times)
            }
            Modifier::Chance(chance) => {
                placer.random.next_float() < *chance && self.walk(placer, rest, (x, y, z))
            }
            Modifier::InSquare => {
                let x = x + placer.random.next_int_bounded(CHUNK);
                let z = z + placer.random.next_int_bounded(CHUNK);
                self.walk(placer, rest, (x, y, z))
            }
            Modifier::Heightmap(map) => {
                let y = placer.region.height(*map, x, z);
                y > MIN_Y && self.walk(placer, rest, (x, y, z))
            }
            Modifier::Offset([dx, dy, dz]) => {
                let mut draw =
                    |axis: &IntProvider| axis.sample(placer.random).clamp(-MAX_OFFSET, MAX_OFFSET);
                let x = x + draw(dx);
                let y = y + draw(dy);
                let z = z + draw(dz);
                self.walk(placer, rest, (x, y, z))
            }
            Modifier::HeightRange(height) => {
                let y = height.sample(placer.random);
                self.walk(placer, rest, (x, y, z))
            }
            Modifier::Biome => {
                let listed = placer
                    .biome(x, y, z)
                    .and_then(|biome| placer.biomes.get(usize::from(biome)))
                    .is_some_and(|listed| *listed);
                listed && self.walk(placer, rest, (x, y, z))
            }
            Modifier::Filter(predicate) => {
                predicate.test(placer.region, x, y, z) && self.walk(placer, rest, (x, y, z))
            }
            Modifier::SurfaceRelative { map, min, max } => {
                let above = i64::from(y) - i64::from(placer.region.height(*map, x, z));
                (i64::from(*min)..=i64::from(*max)).contains(&above)
                    && self.walk(placer, rest, (x, y, z))
            }
            Modifier::WaterDepth(most) => {
                let floor = placer.region.height(HeightmapKind::OceanFloor, x, z);
                let surface = placer.region.height(HeightmapKind::WorldSurface, x, z);
                surface - floor <= *most && self.walk(placer, rest, (x, y, z))
            }
            Modifier::Scan {
                step,
                max_steps,
                target,
                allowed,
            } => {
                let region = &*placer.region;
                let allowed = |y: i32| {
                    allowed
                        .as_ref()
                        .is_none_or(|allowed| allowed.test(region, x, y, z))
                };
                if !allowed(y) {
                    return false;
                }
                let mut at = y;
                for _ in 0..*max_steps {
                    if target.test(region, x, at, z) {
                        return self.walk(placer, rest, (x, at, z));
                    }
                    at += step;
                    if !(MIN_Y..MAX_Y).contains(&at) {
                        return false;
                    }
                    if !allowed(at) {
                        break;
                    }
                }
                target.test(region, x, at, z) && self.walk(placer, rest, (x, at, z))
            }
            Modifier::NoiseThresholdCount {
                level,
                below,
                above,
            } => {
                let noise = simplex::biome_info(
                    f64::from(x) / THRESHOLD_NOISE_SCALE,
                    f64::from(z) / THRESHOLD_NOISE_SCALE,
                );
                let times = if noise < *level { *below } else { *above };
                self.repeat(placer, rest, (x, y, z), times)
            }
            Modifier::NoiseBasedCount {
                ratio,
                factor,
                offset,
            } => {
                let noise = simplex::biome_info(f64::from(x) / factor, f64::from(z) / factor);
                let times = ((noise + offset) * f64::from(*ratio)).ceil() as i32;
                self.repeat(placer, rest, (x, y, z), times)
            }
            Modifier::EveryLayer(count) => self.every_layer(placer, count, rest, (x, z)),
            Modifier::Fixed(positions) => {
                let mut any = false;
                for &(px, py, pz) in positions {
                    if (px >> 4, pz >> 4) == (x >> 4, z >> 4) {
                        any |= self.walk(placer, rest, (px, py, pz));
                    }
                }
                any
            }
            Modifier::OneOf(choices) => {
                let pick = placer.random.next_int_bounded(choices.len() as i32) as usize;
                choices
                    .get(pick)
                    .is_some_and(|choice| self.step(placer, choice, rest, (x, y, z)))
            }
            Modifier::Cuboid {
                xz,
                y: tall,
                interior,
                edges,
            } => {
                let width = xz.sample(placer.random);
                let height = tall.sample(placer.random);
                let depth = xz.sample(placer.random);
                let mut any = false;
                for dx in 0..=width {
                    for dy in 0..=height {
                        for dz in 0..=depth {
                            // How many pairs of faces the block touches: none
                            // inside, one on a face, more on edges.
                            let faces = i32::from(dx == 0 || dx == width)
                                + i32::from(dy == 0 || dy == height)
                                + i32::from(dz == 0 || dz == depth);
                            if (faces == 0 && !interior) || (faces > 1 && !edges) {
                                continue;
                            }
                            any |= self.walk(placer, rest, (x + dx, y + dy, z + dz));
                        }
                    }
                }
                any
            }
        }
    }

    /// Some positions on every floor of a column, from the top down.
    fn every_layer(
        &self,
        placer: &mut Placer<'_, '_>,
        count: &IntProvider,
        rest: &[Modifier],
        (x, z): (i32, i32),
    ) -> bool {
        let mut any = false;
        for layer in 0.. {
            let mut found = false;
            for _ in 0..count.sample(placer.random) {
                let x = x + placer.random.next_int_bounded(CHUNK);
                let z = z + placer.random.next_int_bounded(CHUNK);
                let top = placer.region.height(HeightmapKind::MotionBlocking, x, z);
                if let Some(y) = floor_below(placer, x, top, z, layer) {
                    found = true;
                    any |= self.walk(placer, rest, (x, y, z));
                }
            }
            if !found {
                break;
            }
        }
        any
    }
}

/// The free block above the `layer`th floor under `top`.
fn floor_below(placer: &Placer<'_, '_>, x: i32, top: i32, z: i32, layer: i32) -> Option<i32> {
    let blocks = placer.region.blocks;
    let open = |y: i32| {
        let state = placer.region.get(x, y, z);
        blocks.is_air(state) || blocks.is_liquid(state)
    };
    let mut left = layer;
    for y in (MIN_Y + 1..=top).rev() {
        if open(y)
            && !open(y - 1)
            && blocks.name(placer.region.get(x, y - 1, z)) != "minecraft:bedrock"
        {
            if left == 0 {
                return Some(y);
            }
            left -= 1;
        }
    }
    None
}
