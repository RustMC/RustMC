//! Ore veins and stone blobs.
//!
//! Why: about a hundred veins run per chunk, more than any other feature, so
//! the replacement rules are folded at load into one state set per target and
//! height band; testing a block is a bit read.
//! Done: the vein shape, the anchor test, air exposure and every rule test of
//! the Overworld ores, bit for bit as the older `vanilla::feature` engine
//! places them. Not done: `random_block_match`, which only structures use.
//!
//! Sources: minecraft.wiki `Ore (feature)`, `Ore`; docs/PROVENANCE.md for the
//! order of draws.

use std::f32::consts::PI;

use serde_json::Value;

use super::feature::Placer;
use super::provider::{Loader, float_or, int, int_or, need};
use crate::vanilla::feature::{HeightmapKind, mth_sin};
use crate::vanilla::random::DecorationRandom;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::{MAX_Y, MIN_Y};
use crate::worldgen::{Region, State};

/// The largest vein the format allows.
const MAX_SIZE: i32 = 64;

/// Rows a single point of the largest vein can reach along one axis: its
/// radius is at most half of `2 * MAX_SIZE / 16 + 1`.
const MAX_SPAN: usize = 16;

/// A replacement rule as written; only used while loading.
enum Rule {
    In(StateSet),
    Height(i32, i32),
    Always,
    Any(Vec<Rule>),
    All(Vec<Rule>),
    Not(Box<Rule>),
}

impl Rule {
    fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let kind = value
            .get("predicate_type")
            .or_else(|| value.get("type"))
            .and_then(Value::as_str)
            .ok_or("rule without a type")?;
        let list = || -> Result<Vec<Self>, String> {
            need(value, "rules")?
                .as_array()
                .ok_or("rules is not a list")?
                .iter()
                .map(|rule| Self::parse(rule, loader))
                .collect()
        };
        Ok(match kind.strip_prefix("minecraft:").unwrap_or(kind) {
            "tag_match" => {
                let tag = need(value, "tag")?.as_str().ok_or("tag is not a name")?;
                Self::In(loader.blocks.tag(tag))
            }
            "block_match" => Self::In(loader.blocks.holder_set(need(value, "block")?)),
            "matching_blocks" => Self::In(loader.blocks.holder_set(need(value, "blocks")?)),
            "blockstate_match" => {
                let state = loader.blocks.parse(need(value, "block_state")?)?;
                Self::In(loader.states(|other| other == state))
            }
            "height_match" => {
                Self::Height(int(value, "min_inclusive")?, int(value, "max_inclusive")?)
            }
            "always_true" => Self::Always,
            "any_of" => Self::Any(list()?),
            "all_of" => Self::All(list()?),
            "not" => Self::Not(Box::new(Self::parse(need(value, "rule")?, loader)?)),
            other => return Err(format!("ore rule {other}")),
        })
    }

    fn test(&self, state: State, y: i32) -> bool {
        match self {
            Self::In(set) => set.contains(state),
            Self::Height(min, max) => (*min..=*max).contains(&y),
            Self::Always => true,
            Self::Any(rules) => rules.iter().any(|rule| rule.test(state, y)),
            Self::All(rules) => rules.iter().all(|rule| rule.test(state, y)),
            Self::Not(rule) => !rule.test(state, y),
        }
    }

    /// Adds the rows where the rule may change its answer.
    fn cuts(&self, rows: &mut Vec<i32>) {
        match self {
            Self::Height(min, max) => rows.extend([*min, max.saturating_add(1)]),
            Self::Any(rules) | Self::All(rules) => rules.iter().for_each(|rule| rule.cuts(rows)),
            Self::Not(rule) => rule.cuts(rows),
            Self::In(_) | Self::Always => {}
        }
    }
}

/// The targets that apply from a row up to the next band.
#[derive(Debug)]
struct Band {
    from: i32,
    targets: Vec<(StateSet, State)>,
}

/// An `ore` configured feature.
#[derive(Debug)]
pub struct Ore {
    size: i32,
    /// Chance that a block open to air is left alone.
    discard: f32,
    /// Replacements by height, highest band first.
    bands: Vec<Band>,
    /// How much the radius draw of each point along the vein counts.
    swell: Vec<f64>,
}

/// Memory one vein needs, reused by the next.
#[derive(Debug, Default)]
pub struct Scratch {
    points: Vec<[f64; 4]>,
    visited: Vec<u64>,
}

impl Ore {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let size = int_or(value, "size", 0)?;
        if !(0..=MAX_SIZE).contains(&size) {
            return Err(format!("vein size {size}"));
        }
        let mut rules = Vec::new();
        for target in need(value, "targets")?.as_array().ok_or("no target list")? {
            rules.push((
                Rule::parse(need(target, "target")?, loader)?,
                loader.blocks.parse(need(target, "state")?)?,
            ));
        }
        let mut rows = vec![MIN_Y];
        rules.iter().for_each(|(rule, _)| rule.cuts(&mut rows));
        rows.retain(|row| (MIN_Y..MAX_Y).contains(row));
        rows.sort_unstable_by(|a, b| b.cmp(a));
        rows.dedup();
        let bands = rows
            .into_iter()
            .map(|from| Band {
                from,
                targets: rules
                    .iter()
                    .map(|(rule, state)| (loader.states(|old| rule.test(old, from)), *state))
                    .collect(),
            })
            .collect();
        Ok(Self {
            size,
            discard: float_or(value, "discard_chance_on_air_exposure", 0.0)?,
            bands,
            swell: (0..size)
                .map(|index| {
                    let along = index as f32 / size as f32;
                    f64::from(mth_sin(f64::from(PI * along)) + 1.0)
                })
                .collect(),
        })
    }

    pub fn place(&self, placer: &mut Placer<'_, '_>, x: i32, y: i32, z: i32) -> bool {
        let random = &mut *placer.random;
        let region = &mut *placer.region;
        let size = self.size as f32;
        let angle = random.next_float() * PI;
        let scale = size / 8.0;
        let span = ((size / 16.0 * 2.0 + 1.0) / 2.0).ceil() as i32;
        let (sin, cos) = f64::from(angle).sin_cos();
        let extent = f64::from(scale);
        let start_y = f64::from(y + random.next_int_bounded(3) - 2);
        let end_y = f64::from(y + random.next_int_bounded(3) - 2);
        let start = (
            f64::from(x) + sin * extent,
            start_y,
            f64::from(z) + cos * extent,
        );
        let end = (
            f64::from(x) - sin * extent,
            end_y,
            f64::from(z) - cos * extent,
        );
        let reach = scale.ceil() as i32;
        let shape = Box3 {
            x: x - reach - span,
            y: y - 2 - span,
            z: z - reach - span,
            width: 2 * (reach + span),
            height: 2 * (span + 2),
        };
        let (lowest, highest) = placer.ground;
        if shape.y > highest || shape.y > lowest && !shape.touches_ground(region) {
            return false;
        }
        let scratch = &mut placer.scratch;
        scratch.points.clear();
        for (index, swell) in self.swell.iter().enumerate() {
            let along = f64::from(index as f32 / size);
            let jitter = random.next_double() * f64::from(self.size) / 16.0;
            scratch.points.push([
                start.0 + along * (end.0 - start.0),
                start.1 + along * (end.1 - start.1),
                start.2 + along * (end.2 - start.2),
                (swell * jitter + 1.0) / 2.0,
            ]);
        }
        drop_swallowed(&mut scratch.points);
        self.fill(region, random, &shape, scratch)
    }

    fn fill(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        shape: &Box3,
        scratch: &mut Scratch,
    ) -> bool {
        let Scratch { points, visited } = scratch;
        // One word per row along z, whose length the size limit keeps small.
        let words = (shape.width * shape.height) as usize;
        visited.clear();
        visited.resize(words, 0);
        let mut placed = false;
        for &[cx, cy, cz, radius] in points.iter().filter(|point| point[3] >= 0.0) {
            let low = |center: f64, edge: i32| ((center - radius).floor() as i32).max(edge);
            let high = |center: f64, low: i32| ((center + radius).floor() as i32).max(low);
            let (min_x, min_y, min_z) = (low(cx, shape.x), low(cy, shape.y), low(cz, shape.z));
            let (max_x, max_y, max_z) = (high(cx, min_x), high(cy, min_y), high(cz, min_z));
            let square = |at: i32, center: f64| {
                let distance = (f64::from(at) + 0.5 - center) / radius;
                distance * distance
            };
            let rows = ((max_y - min_y) as usize + 1).min(MAX_SPAN);
            let depth = ((max_z - min_z) as usize + 1).min(MAX_SPAN);
            let (mut squares_y, mut squares_z) = ([0.0; MAX_SPAN], [f64::INFINITY; MAX_SPAN]);
            for (square_y, y) in squares_y[..rows].iter_mut().zip(min_y..) {
                *square_y = square(y, cy);
            }
            for (square_z, z) in squares_z[..depth].iter_mut().zip(min_z..) {
                *square_z = square(z, cz);
            }
            for x in min_x..=max_x {
                let dx = square(x, cx);
                if dx >= 1.0 {
                    continue;
                }
                for (dy, y) in squares_y[..rows].iter().zip(min_y..) {
                    if dx + dy >= 1.0 || !(MIN_Y..MAX_Y).contains(&y) {
                        continue;
                    }
                    let word = ((y - shape.y) * shape.width + x - shape.x) as usize;
                    let Some(visited) = visited.get_mut(word) else {
                        continue;
                    };
                    let near = dx + dy;
                    let mut inside = 0u64;
                    for (bit, dz) in squares_z.iter().enumerate() {
                        inside |= u64::from(near + dz < 1.0) << bit;
                    }
                    let first = min_z - shape.z;
                    let mut fresh = inside << first & !*visited;
                    *visited |= fresh;
                    if self.discard <= 0.0 {
                        // Nothing is drawn, so the row can go in one step.
                        if let Some(band) = self.bands.iter().find(|band| band.from <= y) {
                            placed |= region.replace_row((x, y, shape.z), fresh, &band.targets);
                        }
                        continue;
                    }
                    while fresh != 0 {
                        let z = shape.z + fresh.trailing_zeros() as i32;
                        fresh &= fresh - 1;
                        placed |= self.replace(region, random, (x, y, z));
                    }
                }
            }
        }
        placed
    }

    /// Replaces one block when a target accepts it.
    #[inline]
    fn replace(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        (x, y, z): (i32, i32, i32),
    ) -> bool {
        let Some(band) = self.bands.iter().find(|band| band.from <= y) else {
            return false;
        };
        let old = region.get(x, y, z);
        for (from, to) in &band.targets {
            if from.contains(old) && (self.keeps_exposed(random) || !touches_air(region, x, y, z)) {
                return region.set(x, y, z, *to);
            }
        }
        false
    }

    /// Whether the air test is skipped; only a strict fraction costs a draw.
    fn keeps_exposed(&self, random: &mut DecorationRandom) -> bool {
        self.discard <= 0.0 || self.discard < 1.0 && random.next_float() >= self.discard
    }
}

/// The box a vein stays in.
struct Box3 {
    x: i32,
    y: i32,
    z: i32,
    width: i32,
    height: i32,
}

impl Box3 {
    /// Whether the terrain reaches the box anywhere under it.
    fn touches_ground(&self, region: &mut Region<'_>) -> bool {
        (self.x..=self.x + self.width).any(|x| {
            (self.z..=self.z + self.width)
                .any(|z| self.y <= region.height(HeightmapKind::OceanFloorWg, x, z))
        })
    }
}

/// Marks the points whose sphere lies inside another one.
fn drop_swallowed(points: &mut [[f64; 4]]) {
    for left in 0..points.len() {
        if points[left][3] <= 0.0 {
            continue;
        }
        for right in left + 1..points.len() {
            if points[right][3] <= 0.0 {
                continue;
            }
            let (a, b) = (points[left], points[right]);
            let larger = a[3] - b[3];
            let distance = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
            if larger * larger > distance {
                points[if larger > 0.0 { right } else { left }][3] = -1.0;
            }
        }
    }
}

fn touches_air(region: &Region<'_>, x: i32, y: i32, z: i32) -> bool {
    [
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
        (-1, 0, 0),
        (1, 0, 0),
    ]
    .iter()
    .any(|(dx, dy, dz)| region.blocks.is_air(region.get(x + dx, y + dy, z + dz)))
}
