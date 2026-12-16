//! Values of terrain formulas inside the 4x8x4 cells of one chunk.
//!
//! Why: the official generator works expensive noise out at cell corners and
//! interpolates between them, so bounds over the corners tell whether a whole
//! cell is solid or empty without looking at its blocks.
//! Done: corner values shared with neighbouring chunks, bounds and block
//! values of every formula the Overworld uses. Not done: nothing known.
//!
//! Sources: minecraft.wiki `Density function`; the official world generation
//! data; checked against `crate::vanilla::generator`.

use std::sync::OnceLock;

use crate::vanilla::density::{BinaryKind, UnaryKind};
use crate::worldgen::chunk::{HEIGHT, MIN_Y};
use crate::worldgen::climate::{CORNER_ROWS, Climate, Corners as CornerColumn};
use crate::worldgen::noise::Rows;
use crate::worldgen::program::{CELL_HEIGHT, CELL_WIDTH, Column, Id, Op, Program};

/// Cells along each axis of a chunk.
pub const CELLS_HIGH: usize = HEIGHT / CELL_HEIGHT as usize;
pub const CELLS_WIDE: usize = 16 / CELL_WIDTH as usize;
pub const CORNERS_WIDE: usize = CELLS_WIDE + 1;
/// Blocks in one layer of a cell and in one cell.
pub const LAYER_BLOCKS: usize = (CELL_WIDTH * CELL_WIDTH) as usize;
pub const CELL_BLOCKS: usize = (CELL_WIDTH * CELL_WIDTH * CELL_HEIGHT) as usize;

/// Corner values of one interpolated formula over a chunk.
struct Lattice {
    values: [[f32; CORNER_ROWS]; CORNERS_WIDE * CORNERS_WIDE],
    /// First row whose value only carries the right sign, per corner column.
    signs_from: [usize; CORNERS_WIDE * CORNERS_WIDE],
    ready: u32,
}

/// Evaluates block values of formulas inside one chunk.
pub struct Cells<'a> {
    program: &'a Program,
    column: Column<'a>,
    lattices: Vec<Lattice>,
    /// Corner rows from here up belong to open air only.
    sky_row: usize,
}

/// Cell position: x, y and z in cells.
pub type Cell = (usize, usize, usize);
pub type Block128 = [f32; CELL_BLOCKS];

/// The climates of the chunk and its eastern, southern and diagonal
/// neighbours, indexed `dz * 2 + dx`.
pub type Quad<'c> = [&'c Climate; 4];

impl<'a> Cells<'a> {
    pub fn new(program: &'a Program) -> Self {
        Self {
            program,
            column: Column::new(program),
            lattices: program
                .interpolated
                .iter()
                .map(|_| Lattice {
                    values: [[0.0; CORNER_ROWS]; CORNERS_WIDE * CORNERS_WIDE],
                    signs_from: [usize::MAX; CORNERS_WIDE * CORNERS_WIDE],
                    ready: 0,
                })
                .collect(),
            sky_row: CORNER_ROWS,
        }
    }

    pub fn enter(&mut self, sky_row: usize) {
        self.sky_row = sky_row;
        for lattice in &mut self.lattices {
            lattice.ready = 0;
        }
    }

    fn fill_corner(&mut self, quad: &Quad<'_>, slot: usize, at: usize, sky: usize) {
        let (x, z) = (at % CORNERS_WIDE, at / CORNERS_WIDE);
        let climate = quad[z / CELLS_WIDE * 2 + x / CELLS_WIDE];
        let (gx, gz) = (x % CELLS_WIDE, z % CELLS_WIDE);
        let shared = climate.border(slot, gx, gz);
        let lattice = &mut self.lattices[slot];
        if let Some(known) = shared.and_then(OnceLock::get)
            && known.signs_from >= sky
        {
            lattice.values[at] = known.values;
            lattice.signs_from[at] = known.signs_from;
            lattice.ready |= 1 << at;
            return;
        }
        let rows = Rows {
            start: f64::from(MIN_Y),
            step: f64::from(CELL_HEIGHT),
        };
        climate.enter(self.program, &mut self.column, gx, gz, rows);
        self.column.sky = sky;
        let values = self
            .column
            .rows(self.program.interpolated[slot], 0..CORNER_ROWS);
        lattice.values[at].copy_from_slice(&values[..CORNER_ROWS]);
        lattice.signs_from[at] = self.column.signs_from;
        if let Some(shared) = shared {
            shared.get_or_init(|| {
                Box::new(CornerColumn {
                    values: lattice.values[at],
                    signs_from: lattice.signs_from[at],
                })
            });
        }
        self.lattices[slot].ready |= 1 << at;
    }

    /// The eight corners of a cell: for z, for x, for y.
    fn corners(&mut self, quad: &Quad<'_>, slot: usize, (x, y, z): Cell) -> [f32; 8] {
        let first = z * CORNERS_WIDE + x;
        let columns = [
            first,
            first + 1,
            first + CORNERS_WIDE,
            first + CORNERS_WIDE + 1,
        ];
        for at in columns {
            if self.lattices[slot].ready >> at & 1 == 0 {
                self.fill_corner(quad, slot, at, self.sky_row);
            }
        }
        let read = |lattice: &Lattice| {
            let mut out = [0.0; 8];
            for (i, at) in columns.into_iter().enumerate() {
                out[i * 2] = lattice.values[at][y];
                out[i * 2 + 1] = lattice.values[at][y + 1];
            }
            out
        };
        let corners = read(&self.lattices[slot]);
        let shortened = columns
            .into_iter()
            .any(|at| self.lattices[slot].signs_from[at] <= y + 1);
        if !shortened || corners.iter().all(|v| *v <= 0.0) {
            return corners;
        }
        // Solid ground reaches into rows worked out only by sign.
        for at in columns {
            if self.lattices[slot].signs_from[at] <= y + 1 {
                self.fill_corner(quad, slot, at, usize::MAX);
            }
        }
        read(&self.lattices[slot])
    }

    /// Bounds of a formula over a cell. When the upper bound is not positive
    /// the lower one may be missing.
    pub fn bounds(&mut self, quad: &Quad<'_>, id: Id, at: Cell) -> (f32, f32) {
        const ANY: (f32, f32) = (f32::NEG_INFINITY, f32::INFINITY);
        let program = self.program;
        let order = |values: &[f32]| {
            values
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(*v), hi.max(*v))
                })
        };
        match &program.ops[usize::from(id)] {
            Op::Constant(value) => (*value, *value),
            Op::Interpolated { slot, .. } => order(&self.corners(quad, usize::from(*slot), at)),
            Op::Ramp {
                from,
                to,
                start,
                slope,
            } => {
                let bottom = MIN_Y + at.1 as i32 * CELL_HEIGHT;
                let value = |y: i32| start + (y.clamp(*from, *to) - from) as f32 * slope;
                order(&[value(bottom), value(bottom + CELL_HEIGHT - 1)])
            }
            Op::Unary(kind, input) => {
                let (lo, hi) = self.bounds(quad, *input, at);
                match kind {
                    UnaryKind::Abs => {
                        let top = lo.abs().max(hi.abs());
                        (
                            if lo <= 0.0 && hi >= 0.0 {
                                0.0
                            } else {
                                lo.abs().min(hi.abs())
                            },
                            top,
                        )
                    }
                    UnaryKind::Negate => (-hi, -lo),
                    UnaryKind::Squeeze
                    | UnaryKind::Cube
                    | UnaryKind::HalfNegative
                    | UnaryKind::QuarterNegative => (kind.apply(lo), kind.apply(hi)),
                    _ => ANY,
                }
            }
            Op::Binary(kind, left, right) => {
                let (a, b) = self.bounds(quad, *left, at);
                if *kind == BinaryKind::Min && b <= 0.0 {
                    return (f32::NEG_INFINITY, b);
                }
                let (c, d) = self.bounds(quad, *right, at);
                match kind {
                    BinaryKind::Add => (a + c, b + d),
                    BinaryKind::Sub => (a - d, b - c),
                    BinaryKind::Min => (a.min(c), b.min(d)),
                    BinaryKind::Max => (a.max(c), b.max(d)),
                    BinaryKind::Mul if [a, b, c, d].iter().all(|v| v.is_finite()) => {
                        order(&[a * c, a * d, b * c, b * d])
                    }
                    _ => ANY,
                }
            }
            Op::Clamp { input, min, max } => {
                let (lo, hi) = self.bounds(quad, *input, at);
                (lo.clamp(*min, *max), hi.clamp(*min, *max))
            }
            Op::Choose {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let (lo, hi) = self.bounds(quad, *input, at);
                if lo >= *min && hi < *max {
                    self.bounds(quad, *inside, at)
                } else if hi < *min || lo >= *max {
                    self.bounds(quad, *outside, at)
                } else {
                    let (a, b) = self.bounds(quad, *inside, at);
                    let (c, d) = self.bounds(quad, *outside, at);
                    (a.min(c), b.max(d))
                }
            }
            _ => ANY,
        }
    }

    /// Block values of a formula inside a cell, ordered y, z, x.
    pub fn values(&mut self, quad: &Quad<'_>, id: Id, at: Cell, out: &mut Block128) {
        let program = self.program;
        match &program.ops[usize::from(id)] {
            Op::Constant(value) => out.fill(*value),
            Op::Interpolated { slot, .. } => {
                interpolate(&self.corners(quad, usize::from(*slot), at), out)
            }
            Op::Ramp {
                from,
                to,
                start,
                slope,
            } => {
                let bottom = MIN_Y + at.1 as i32 * CELL_HEIGHT;
                for (dy, layer) in out.as_chunks_mut::<LAYER_BLOCKS>().0.iter_mut().enumerate() {
                    let y = bottom + dy as i32;
                    layer.fill(start + (y.clamp(*from, *to) - from) as f32 * slope);
                }
            }
            Op::Unary(kind, input) => {
                self.values(quad, *input, at, out);
                for value in out.iter_mut() {
                    *value = kind.apply(*value);
                }
            }
            Op::Binary(kind, left, right) => {
                let mut other = [0.0; CELL_BLOCKS];
                self.values(quad, *left, at, out);
                self.values(quad, *right, at, &mut other);
                let pairs = out.iter_mut().zip(&other);
                match kind {
                    BinaryKind::Add => pairs.for_each(|(a, b)| *a += b),
                    BinaryKind::Sub => pairs.for_each(|(a, b)| *a -= b),
                    BinaryKind::Mul => pairs.for_each(|(a, b)| *a *= b),
                    BinaryKind::Min => pairs.for_each(|(a, b)| *a = if *a < *b { *a } else { *b }),
                    BinaryKind::Max => pairs.for_each(|(a, b)| *a = if *a > *b { *a } else { *b }),
                    BinaryKind::Div => {
                        pairs.for_each(|(a, b)| *a = if *a == 0.0 { 0.0 } else { *a / b })
                    }
                }
            }
            Op::Clamp { input, min, max } => {
                self.values(quad, *input, at, out);
                for value in out.iter_mut() {
                    *value = value.clamp(*min, *max);
                }
            }
            Op::Choose {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let mut chooser = [0.0; CELL_BLOCKS];
                self.values(quad, *input, at, &mut chooser);
                let count = chooser.iter().filter(|v| **v >= *min && **v < *max).count();
                if count == CELL_BLOCKS {
                    return self.values(quad, *inside, at, out);
                }
                self.values(quad, *outside, at, out);
                if count > 0 {
                    let mut chosen = [0.0; CELL_BLOCKS];
                    self.values(quad, *inside, at, &mut chosen);
                    for i in 0..CELL_BLOCKS {
                        if chooser[i] >= *min && chooser[i] < *max {
                            out[i] = chosen[i];
                        }
                    }
                }
            }
            // Formulas that are not built from interpolated parts.
            _ => {
                let climate = quad[0];
                let (x, z) = (
                    climate.x * 16 + at.0 as i32 * CELL_WIDTH,
                    climate.z * 16 + at.2 as i32 * CELL_WIDTH,
                );
                let bottom = MIN_Y + at.1 as i32 * CELL_HEIGHT;
                for (i, value) in out.iter_mut().enumerate() {
                    let (dx, dz, dy) = (i as i32 & 3, i as i32 >> 2 & 3, i as i32 >> 4);
                    self.column.move_to(
                        x + dx,
                        z + dz,
                        Rows {
                            start: 0.0,
                            step: 1.0,
                        },
                    );
                    *value = self.column.at(id, bottom + dy);
                }
            }
        }
    }
}

/// Trilinear interpolation of cell corners (for z, for x, for y).
fn interpolate(corners: &[f32; 8], out: &mut Block128) {
    let mix = |a: f32, b: f32, t: f32| a + t * (b - a);
    for (dy, layer) in out.as_chunks_mut::<LAYER_BLOCKS>().0.iter_mut().enumerate() {
        let t = dy as f32 / CELL_HEIGHT as f32;
        let edges: [f32; 4] = std::array::from_fn(|i| mix(corners[i * 2], corners[i * 2 + 1], t));
        for (dz, row) in layer
            .as_chunks_mut::<{ CELL_WIDTH as usize }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let t = dz as f32 / CELL_WIDTH as f32;
            let (west, east) = (mix(edges[0], edges[2], t), mix(edges[1], edges[3], t));
            for (dx, value) in row.iter_mut().enumerate() {
                *value = west + dx as f32 / CELL_WIDTH as f32 * (east - west);
            }
        }
    }
}
