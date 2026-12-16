//! Cave and canyon carving from recorded walks.
//!
//! Why: a tunnel starting up to eight chunks away can cut through a chunk,
//! so a chunk must look at 289 possible starts. Each start's walk is run
//! once, recorded as the ellipsoids it carves, and shared by every chunk it
//! passes through.
//! Done: recording and stamping with the game's own order of random draws.
//! Not done: nothing known.
//!
//! Sources: `crate::vanilla::carver` (RustMC's checked implementation).

use crate::vanilla::carver::{Carver, CarverContext, Ellipsoid, Skip, Stamp};
use crate::vanilla::random::LegacyRandom;

use super::chunk::{COLUMNS, HEIGHT, MIN_Y};

/// Chunks in each direction whose walks can reach a chunk.
pub const REACH: i32 = 8;
/// Rows at the top and bottom that are never carved.
const TOP_MARGIN: i32 = 7;
const BOTTOM_MARGIN: i32 = 1;

#[derive(Debug, Clone, Copy)]
enum Shape {
    /// Nothing at or below this fraction of the height: a flat cave floor.
    Cave { floor: f64 },
    /// Width factors per height, by index into [`Walks::widths`].
    Canyon { widths: usize },
}

#[derive(Debug, Clone, Copy)]
struct Cut {
    body: Ellipsoid,
    shape: Shape,
}

/// Everything carved by the walks that start in one chunk.
#[derive(Debug, Default)]
pub struct Walks {
    cuts: Vec<Cut>,
    widths: Vec<Vec<f32>>,
    /// Block bounds of all cuts: min x, max x, min z, max z.
    bounds: [f64; 4],
}

impl Stamp for Walks {
    fn reaches(&self, _: f64, _: f64, _: i32, _: i32, _: f32) -> bool {
        true
    }

    fn stamp(&mut self, body: &Ellipsoid, skip: &Skip<'_>) {
        let shape = match skip {
            Skip::Cave { floor } => Shape::Cave { floor: *floor },
            Skip::Canyon { width, .. } => {
                if self
                    .widths
                    .last()
                    .is_none_or(|last| last.as_slice() != *width)
                {
                    self.widths.push(width.to_vec());
                }
                Shape::Canyon {
                    widths: self.widths.len() - 1,
                }
            }
        };
        let reach = body.horizontal_radius + 1.0;
        let edges = [
            body.x - reach,
            body.x + reach,
            body.z - reach,
            body.z + reach,
        ];
        if self.cuts.is_empty() {
            self.bounds = edges;
        } else {
            for (i, edge) in edges.into_iter().enumerate() {
                let bound = &mut self.bounds[i];
                *bound = if i % 2 == 0 {
                    bound.min(edge)
                } else {
                    bound.max(edge)
                };
            }
        }
        self.cuts.push(Cut { body: *body, shape });
    }
}

/// Rows of one column set in a bit mask, lowest bit first.
const WORDS: usize = HEIGHT / 64;

/// The carved blocks of one chunk, a run of bits per column.
pub struct Carved {
    pub columns: [[u64; WORDS]; COLUMNS],
    pub any: bool,
}

impl Default for Carved {
    fn default() -> Self {
        Self {
            columns: [[0; WORDS]; COLUMNS],
            any: false,
        }
    }
}

impl Carved {
    pub fn clear(&mut self) {
        if self.any {
            self.columns = [[0; WORDS]; COLUMNS];
            self.any = false;
        }
    }
}

impl Walks {
    /// Runs every walk starting in a chunk.
    pub fn record(
        carvers: &[Option<Carver>],
        context: &CarverContext,
        world_seed: i64,
        x: i32,
        z: i32,
    ) -> Self {
        let mut walks = Self::default();
        let mut random = LegacyRandom::new(0);
        for (index, carver) in carvers.iter().enumerate() {
            let Some(carver) = carver else { continue };
            random.set_large_feature_seed(world_seed.wrapping_add(index as i64), x, z);
            if carver.is_start_chunk(&mut random) {
                carver.walk(context, &mut random, (x, z), &mut walks);
            }
        }
        walks
    }

    /// Marks what these walks carve out of chunk `(x, z)`.
    pub fn stamp_into(&self, carved: &mut Carved, x: i32, z: i32) {
        let (west, north) = (f64::from(x * 16), f64::from(z * 16));
        let [min_x, max_x, min_z, max_z] = self.bounds;
        if self.cuts.is_empty()
            || max_x < west
            || min_x > west + 16.0
            || max_z < north
            || min_z > north + 16.0
        {
            return;
        }
        for cut in &self.cuts {
            let body = &cut.body;
            let reach = body.horizontal_radius + 1.0;
            if body.x + reach < west
                || body.x - reach > west + 16.0
                || body.z + reach < north
                || body.z - reach > north + 16.0
            {
                continue;
            }
            self.cut(cut, carved, x * 16, z * 16);
        }
    }

    fn cut(&self, cut: &Cut, carved: &mut Carved, west: i32, north: i32) {
        let body = &cut.body;
        let (wide, high) = (body.horizontal_radius, body.vertical_radius);
        let local = |centre: f64, origin: i32| {
            let low = ((centre - wide).floor() as i32 - origin - 1).max(0);
            let up = ((centre + wide).floor() as i32 - origin).min(15);
            low..=up
        };
        let lowest = ((body.y - high).floor() as i32 - 1).max(MIN_Y + BOTTOM_MARGIN);
        let highest =
            ((body.y + high).floor() as i32 + 1).min(MIN_Y + HEIGHT as i32 - 1 - TOP_MARGIN);
        for lx in local(body.x, west) {
            let dx = (f64::from(west + lx) + 0.5 - body.x) / wide;
            for lz in local(body.z, north) {
                let dz = (f64::from(north + lz) + 0.5 - body.z) / wide;
                let flat = dx * dx + dz * dz;
                if flat >= 1.0 {
                    continue;
                }
                let bits = &mut carved.columns[(lz << 4 | lx) as usize];
                for y in lowest + 1..=highest {
                    let dy = (f64::from(y) - 0.5 - body.y) / high;
                    let keep = match cut.shape {
                        Shape::Cave { floor } => dy <= floor || flat + dy * dy >= 1.0,
                        Shape::Canyon { widths } => {
                            let factor = f64::from(self.widths[widths][(y - MIN_Y - 1) as usize]);
                            flat * factor + dy * dy / 6.0 >= 1.0
                        }
                    };
                    if !keep {
                        let row = (y - MIN_Y) as usize;
                        bits[row / 64] |= 1 << (row % 64);
                        carved.any = true;
                    }
                }
            }
        }
    }
}
