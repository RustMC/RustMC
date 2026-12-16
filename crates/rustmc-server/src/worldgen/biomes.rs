//! Biome placement: the nearest entry of the placement table per 4x4x4 cell.
//!
//! Why: the Overworld table has 7,594 rows in six climate dimensions, and a
//! chunk asks 1,536 times. Five of the six do not change within a column, and
//! the sixth (depth) has only a handful of distinct intervals, so one search
//! per interval answers a whole column.
//! Done: exact nearest rows with ties to the earlier row, whole columns at a
//! time, and the blurred block-level lookup the game uses for surface blocks
//! and features. Not done: nothing known.
//!
//! Sources: minecraft.wiki `Biome` and `World generation` (fitness is the sum
//! of squared distances to a row's intervals plus its squared offset; biome
//! borders are blurred by a seeded random offset per cell); checked against
//! `crate::vanilla::biome`.

use std::collections::HashMap;

use super::surface::BiomeSet;
use crate::vanilla::biome::{Param, ParameterPoint};

/// Coordinates that stay the same in a column: temperature, humidity,
/// continentalness, erosion, weirdness.
pub type Fixed = [i32; 5];

const LEAF_ROWS: usize = 8;

#[derive(Debug, Clone, Copy)]
struct Interval {
    min: i32,
    max: i32,
}

impl Interval {
    #[inline]
    fn squared_distance(self, value: i32) -> i64 {
        let gap = i64::from((value - self.max).max(self.min - value).max(0));
        gap * gap
    }
}

#[derive(Debug, Clone, Copy)]
struct Row {
    bounds: [Interval; 5],
    penalty: i64,
    /// Position in the whole table, which decides ties.
    index: u32,
    biome: u16,
}

#[derive(Debug)]
struct SearchNode {
    bounds: [Interval; 5],
    /// Rows of a leaf, or the two children.
    content: Content,
}

#[derive(Debug)]
enum Content {
    Rows(std::ops::Range<usize>),
    Split(usize, usize),
}

/// Rows sharing one depth interval.
#[derive(Debug)]
struct Layer {
    depth: Interval,
    rows: Vec<Row>,
    nodes: Vec<SearchNode>,
    root: usize,
}

/// The placement table of one dimension.
#[derive(Debug)]
pub struct BiomeTable {
    /// Biome names by number, in order of first appearance in the table.
    pub names: Vec<String>,
    layers: Vec<Layer>,
}

/// Nearest row found so far in one layer.
#[derive(Debug, Clone, Copy)]
struct Best {
    fitness: i64,
    index: u32,
    row: usize,
}

const NOTHING: Best = Best {
    fitness: i64::MAX,
    index: u32::MAX,
    row: 0,
};

fn distance(bounds: &[Interval; 5], target: &Fixed) -> i64 {
    bounds
        .iter()
        .zip(target)
        .map(|(b, t)| b.squared_distance(*t))
        .sum()
}

fn cover(rows: &[Row]) -> [Interval; 5] {
    std::array::from_fn(|d| Interval {
        min: rows.iter().map(|r| r.bounds[d].min).min().unwrap_or(0),
        max: rows.iter().map(|r| r.bounds[d].max).max().unwrap_or(0),
    })
}

impl Layer {
    fn build(depth: Interval, rows: Vec<Row>) -> Self {
        let mut layer = Self {
            depth,
            rows,
            nodes: Vec::new(),
            root: 0,
        };
        layer.root = layer.split(0..layer.rows.len());
        layer
    }

    fn split(&mut self, range: std::ops::Range<usize>) -> usize {
        let rows = &mut self.rows[range.clone()];
        let bounds = cover(rows);
        let content = if rows.len() <= LEAF_ROWS {
            Content::Rows(range)
        } else {
            let centre = |row: &Row, d: usize| row.bounds[d].min + row.bounds[d].max;
            let spread = |d: usize| {
                let centres = rows.iter().map(|row| centre(row, d));
                centres.clone().max().unwrap_or(0) - centres.min().unwrap_or(0)
            };
            let widest = (0..5).max_by_key(|d| spread(*d)).unwrap_or(0);
            rows.sort_by_key(|row| centre(row, widest));
            let middle = range.start + range.len() / 2;
            let (low, high) = (
                self.split(range.start..middle),
                self.split(middle..range.end),
            );
            Content::Split(low, high)
        };
        self.nodes.push(SearchNode { bounds, content });
        self.nodes.len() - 1
    }

    fn search(&self, node: usize, target: &Fixed, best: &mut Best) {
        match &self.nodes[node].content {
            Content::Rows(range) => {
                for row in range.clone() {
                    self.consider(row, target, best);
                }
            }
            Content::Split(a, b) => {
                let (a, b) = (*a, *b);
                let (near_a, near_b) = (
                    distance(&self.nodes[a].bounds, target),
                    distance(&self.nodes[b].bounds, target),
                );
                let order = if near_a <= near_b {
                    [(a, near_a), (b, near_b)]
                } else {
                    [(b, near_b), (a, near_a)]
                };
                for (child, near) in order {
                    // An equal fitness can still win by coming earlier.
                    if near <= best.fitness {
                        self.search(child, target, best);
                    }
                }
            }
        }
    }

    #[inline]
    fn consider(&self, row: usize, target: &Fixed, best: &mut Best) {
        let candidate = &self.rows[row];
        let fitness = distance(&candidate.bounds, target) + candidate.penalty;
        if (fitness, candidate.index) < (best.fitness, best.index) {
            *best = Best {
                fitness,
                index: candidate.index,
                row,
            };
        }
    }
}

/// The previous winners, which neighbouring columns usually share.
#[derive(Debug, Default, Clone)]
pub struct Hints(Vec<usize>);

impl BiomeTable {
    pub fn new(entries: &[(String, ParameterPoint)]) -> Result<Self, String> {
        let narrow = |p: &Param| -> Result<Interval, String> {
            let side =
                |v: i64| i32::try_from(v).map_err(|_| "climate value out of range".to_owned());
            Ok(Interval {
                min: side(p.min)?,
                max: side(p.max)?,
            })
        };
        let mut names: Vec<String> = Vec::new();
        let mut numbers: HashMap<&str, u16> = HashMap::new();
        let mut layers: Vec<(Interval, Vec<Row>)> = Vec::new();
        for (index, (name, point)) in entries.iter().enumerate() {
            let biome = *numbers.entry(name).or_insert_with(|| {
                names.push(name.clone());
                names.len() as u16 - 1
            });
            let depth = narrow(&point.depth)?;
            let row = Row {
                bounds: [
                    narrow(&point.temperature)?,
                    narrow(&point.humidity)?,
                    narrow(&point.continentalness)?,
                    narrow(&point.erosion)?,
                    narrow(&point.weirdness)?,
                ],
                penalty: point.offset * point.offset,
                index: index as u32,
                biome,
            };
            match layers
                .iter_mut()
                .find(|(d, _)| (d.min, d.max) == (depth.min, depth.max))
            {
                Some((_, rows)) => rows.push(row),
                None => layers.push((depth, vec![row])),
            }
        }
        if layers.is_empty() {
            return Err("the biome placement table is empty".to_owned());
        }
        if names.len() > BiomeSet::BITS as usize {
            return Err(format!("{} biomes do not fit the biome sets", names.len()));
        }
        let layers = layers
            .into_iter()
            .map(|(depth, rows)| Layer::build(depth, rows))
            .collect();
        Ok(Self { names, layers })
    }

    /// The number of a biome name.
    pub fn number(&self, name: &str) -> Option<u16> {
        self.names.iter().position(|n| n == name).map(|i| i as u16)
    }

    /// Fills `out[i]` with the biome at `depths[i]` for one column.
    pub fn column(&self, target: &Fixed, depths: &[i32], hints: &mut Hints, out: &mut [u16]) {
        /// Distinct depth intervals handled without allocating.
        const MOST_LAYERS: usize = 16;
        hints.0.resize(self.layers.len(), 0);
        let mut winners = [(NOTHING, 0u16); MOST_LAYERS];
        let count = self.layers.len().min(MOST_LAYERS);
        for (i, layer) in self.layers.iter().take(count).enumerate() {
            let mut best = NOTHING;
            layer.consider(hints.0[i], target, &mut best);
            layer.search(layer.root, target, &mut best);
            hints.0[i] = best.row;
            winners[i] = (best, layer.rows[best.row].biome);
        }
        for (out, depth) in out.iter_mut().zip(depths) {
            let mut best = (i64::MAX, u32::MAX);
            for ((winner, biome), layer) in winners[..count].iter().zip(&self.layers) {
                let fitness = winner.fitness + layer.depth.squared_distance(*depth);
                if (fitness, winner.index) < best {
                    best = (fitness, winner.index);
                    *out = *biome;
                }
            }
        }
    }
}

/// Climate values are compared as integers in steps of 1/10,000.
#[inline]
pub fn quantize(value: f32) -> i32 {
    (value * 10_000.0) as i32
}

/// The seeded blur of biome borders at block level.
#[derive(Debug, Clone, Copy)]
pub struct Blur {
    seed: i64,
}

impl Blur {
    /// The blur seed is the first eight bytes of the SHA-256 of the world
    /// seed, both little-endian.
    pub fn new(world_seed: i64) -> Self {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(world_seed.to_le_bytes());
        let mut first = [0u8; 8];
        first.copy_from_slice(&digest[..8]);
        Self {
            seed: i64::from_le_bytes(first),
        }
    }

    /// The 4x4x4 cell whose biome a block takes: of the eight cells around
    /// it, the one whose randomly shifted centre is nearest.
    pub fn cell(&self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        let (cx, cy, cz) = ((x - 2) >> 2, (y - 2) >> 2, (z - 2) >> 2);
        let corner = nearest(&self.corners(cx, cy, cz), x, y, z);
        let (dx, dy, dz) = offsets(corner);
        (cx + dx, cy + dy, cz + dz)
    }

    /// The shifted centres of the eight cells around a block, the same for
    /// all blocks between the same centres.
    pub fn corners(&self, cx: i32, cy: i32, cz: i32) -> Corners {
        std::array::from_fn(|corner| {
            let (dx, dy, dz) = offsets(corner);
            self.shift(cx + dx, cy + dy, cz + dz)
        })
    }

    fn shift(&self, x: i32, y: i32, z: i32) -> [f64; 3] {
        let mix = |state: i64, salt: i64| {
            const FACTOR: i64 = 6_364_136_223_846_793_005;
            const OFFSET: i64 = 1_442_695_040_888_963_407;
            state
                .wrapping_mul(state.wrapping_mul(FACTOR).wrapping_add(OFFSET))
                .wrapping_add(salt)
        };
        let shift = |state: i64| ((state >> 24).rem_euclid(1024) as f64 / 1024.0 - 0.5) * 0.9;
        let mut state = self.seed;
        for salt in [x, y, z, x, y, z] {
            state = mix(state, i64::from(salt));
        }
        let shift_x = shift(state);
        state = mix(state, self.seed);
        let shift_y = shift(state);
        state = mix(state, self.seed);
        [shift_x, shift_y, shift(state)]
    }
}

/// Random shifts of eight neighbouring cell centres, by [`offsets`].
pub type Corners = [[f64; 3]; 8];

/// Cell offsets of a corner number.
#[inline]
pub fn offsets(corner: usize) -> (i32, i32, i32) {
    let bit = |shift: usize| (corner >> shift & 1) as i32;
    (bit(2), bit(1), bit(0))
}

/// The corner nearest to a block; the first one wins a tie.
#[inline]
pub fn nearest(corners: &Corners, x: i32, y: i32, z: i32) -> usize {
    let part = |v: i32| f64::from((v - 2) & 3) / 4.0;
    let (fx, fy, fz) = (part(x), part(y), part(z));
    let square = |v: f64| v * v;
    let mut best = (f64::INFINITY, 0);
    for (corner, [sx, sy, sz]) in corners.iter().enumerate() {
        let (dx, dy, dz) = offsets(corner);
        let distance = square(fz - f64::from(dz) + sz)
            + square(fy - f64::from(dy) + sy)
            + square(fx - f64::from(dx) + sx);
        if distance < best.0 {
            best = (distance, corner);
        }
    }
    best.1
}

#[cfg(test)]
mod tests;
