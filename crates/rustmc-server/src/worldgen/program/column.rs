//! Evaluates a compiled program over one column of rows.
//!
//! Why: neighbouring rows of a column share all horizontal work, and whole
//! rows of values are computed by loops the compiler can vectorise.
//! Done: flat values once per column, rows on demand, sign-only evaluation in
//! open air. Not done: nothing known.

use std::ops::Range;

use super::{Id, Op, Program};
use crate::vanilla::density::{BinaryKind, UnaryKind};
use crate::worldgen::noise::{MAX_COLUMN, Rows};

/// Evaluates a [`Program`] over one column at a time.
pub struct Column<'a> {
    program: &'a Program,
    x: i32,
    z: i32,
    rows: Rows,
    /// Values of flat operations, valid when `flat_age` equals `age`.
    flat: Vec<f32>,
    flat_age: Vec<u32>,
    /// Values per operation and row with the range that is filled.
    values: Vec<Vec<f32>>,
    filled: Vec<(u32, u16, u16)>,
    age: u32,
    /// Rows from here up are known to lie in open air, where only the sign
    /// of a formula matters.
    pub sky: usize,
    /// First row whose value was cut short because only its sign matters.
    pub signs_from: usize,
}

impl<'a> Column<'a> {
    pub fn new(program: &'a Program) -> Self {
        let count = program.ops.len();
        Self {
            program,
            x: 0,
            z: 0,
            rows: Rows {
                start: 0.0,
                step: 1.0,
            },
            flat: vec![0.0; count],
            flat_age: vec![0; count],
            values: vec![Vec::new(); count],
            filled: vec![(0, 0, 0); count],
            age: 0,
            sky: usize::MAX,
            signs_from: usize::MAX,
        }
    }

    /// Moves to another column; `rows` gives its sample heights.
    pub fn move_to(&mut self, x: i32, z: i32, rows: Rows) {
        (self.x, self.z, self.rows) = (x, z, rows);
        self.sky = usize::MAX;
        self.signs_from = usize::MAX;
        self.age = self.age.wrapping_add(1);
        if self.age == 0 {
            self.flat_age.fill(0);
            self.filled.fill((0, 0, 0));
            self.age = 1;
        }
    }

    /// Supplies a flat value worked out earlier.
    #[inline]
    pub fn preset(&mut self, id: Id, value: f32) {
        self.flat[usize::from(id)] = value;
        self.flat_age[usize::from(id)] = self.age;
    }

    /// The value of a flat operation in this column.
    pub fn flat(&mut self, id: Id) -> f32 {
        let index = usize::from(id);
        if self.flat_age[index] == self.age {
            return self.flat[index];
        }
        let program = self.program;
        let (x, z) = (f64::from(self.x), f64::from(self.z));
        let value = match &program.ops[index] {
            Op::Constant(value) => *value,
            Op::Noise {
                noise,
                xz,
                shift_x,
                shift_z,
                ..
            } => {
                let shift_x = shift_x.map_or(0.0, |id| f64::from(self.flat(id)));
                let shift_z = shift_z.map_or(0.0, |id| f64::from(self.flat(id)));
                program.noises[usize::from(*noise)].get(x * xz + shift_x, 0.0, z * xz + shift_z)
            }
            Op::Shift { noise, swapped } => {
                // Offset noise is sampled per quarter block and scaled up.
                const SCALE: f64 = 0.25;
                let noise = &program.noises[usize::from(*noise)];
                let (x, z) = (x * SCALE, z * SCALE);
                let raw = if *swapped {
                    noise.get(z, x, 0.0)
                } else {
                    noise.get(x, 0.0, z)
                };
                raw * 4.0
            }
            Op::Unary(kind, input) => kind.apply(self.flat(*input)),
            Op::Binary(kind, left, right) => {
                let (left, right) = (self.flat(*left), self.flat(*right));
                binary(*kind, left, right)
            }
            Op::Clamp { input, min, max } => self.flat(*input).clamp(*min, *max),
            Op::Lerp {
                alpha,
                first,
                second,
            } => {
                let (alpha, first) = (self.flat(*alpha), self.flat(*first));
                first + alpha * (self.flat(*second) - first)
            }
            Op::Choose {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let value = self.flat(*input);
                self.flat(if value >= *min && value < *max {
                    *inside
                } else {
                    *outside
                })
            }
            Op::Select {
                input,
                thresholds,
                options,
            } => {
                let value = self.flat(*input);
                self.flat(options[select(thresholds, value)])
            }
            Op::Curve(curve) => curve.sample(&mut |id| self.flat(id)),
            Op::TopSurface {
                density,
                upper,
                lower,
                cell,
            } => {
                let upper = self.flat(*upper);
                self.top_surface(*density, upper, *lower, *cell)
            }
            // Not flat by construction.
            Op::Ramp { .. } | Op::Interpolated { .. } | Op::Blended(_) => 0.0,
        };
        self.flat[index] = value;
        self.flat_age[index] = self.age;
        value
    }

    fn top_surface(&mut self, density: Id, upper: f32, lower: i32, cell: i32) -> f32 {
        let mut y = (upper / cell as f32).floor() as i32 * cell;
        while y > lower {
            if self.at(density, y) > 0.0 {
                return y as f32;
            }
            y -= cell;
        }
        lower as f32
    }

    /// One value at block height `y`, not limited to the column's rows.
    pub fn at(&mut self, id: Id, y: i32) -> f32 {
        if self.program.is_flat(id) {
            return self.flat(id);
        }
        let program = self.program;
        match &program.ops[usize::from(id)] {
            Op::Noise {
                noise,
                xz,
                y: scale,
                shift_x,
                shift_z,
            } => {
                let shift_x = shift_x.map_or(0.0, |id| f64::from(self.flat(id)));
                let shift_z = shift_z.map_or(0.0, |id| f64::from(self.flat(id)));
                program.noises[usize::from(*noise)].get(
                    f64::from(self.x) * xz + shift_x,
                    f64::from(y) * scale,
                    f64::from(self.z) * xz + shift_z,
                )
            }
            Op::Ramp {
                from,
                to,
                start,
                slope,
            } => start + (y.clamp(*from, *to) - from) as f32 * slope,
            Op::Unary(kind, input) => kind.apply(self.at(*input, y)),
            Op::Binary(kind, left, right) => {
                let (left, right) = (self.at(*left, y), self.at(*right, y));
                binary(*kind, left, right)
            }
            Op::Clamp { input, min, max } => self.at(*input, y).clamp(*min, *max),
            Op::Lerp {
                alpha,
                first,
                second,
            } => {
                let alpha = self.at(*alpha, y);
                if alpha == 0.0 {
                    self.at(*first, y)
                } else if alpha == 1.0 {
                    self.at(*second, y)
                } else {
                    let first = self.at(*first, y);
                    first + alpha * (self.at(*second, y) - first)
                }
            }
            Op::Choose {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                let value = self.at(*input, y);
                self.at(
                    if value >= *min && value < *max {
                        *inside
                    } else {
                        *outside
                    },
                    y,
                )
            }
            Op::Select {
                input,
                thresholds,
                options,
            } => {
                let value = self.at(*input, y);
                self.at(options[select(thresholds, value)], y)
            }
            Op::Curve(curve) => curve.sample(&mut |id| self.at(id, y)),
            Op::Blended(index) => {
                let mut out = [0.0];
                let rows = Rows {
                    start: f64::from(y),
                    step: 1.0,
                };
                let (x, z) = (f64::from(self.x), f64::from(self.z));
                program.blended[usize::from(*index)].column(x, rows, z, &mut out);
                out[0]
            }
            Op::Interpolated { input, .. } => self.at(*input, y),
            Op::Constant(_) | Op::Shift { .. } | Op::TopSurface { .. } => self.flat(id),
        }
    }

    /// The values of an operation over `range` of the column's rows. Values
    /// outside the range are unspecified.
    pub fn rows(&mut self, id: Id, range: Range<usize>) -> &[f32] {
        self.fill(id, range);
        &self.values[usize::from(id)]
    }

    fn fill(&mut self, id: Id, mut range: Range<usize>) {
        let index = usize::from(id);
        if range.is_empty() {
            return;
        }
        let (age, start, end) = self.filled[index];
        if age == self.age {
            let (start, end) = (usize::from(start), usize::from(end));
            if start <= range.start && range.end <= end {
                return;
            }
            range = start.min(range.start)..end.max(range.end);
        }
        // Taken out while its inputs are filled; an operation never reads
        // itself.
        let mut out = std::mem::take(&mut self.values[index]);
        if out.is_empty() {
            out = vec![0.0; MAX_COLUMN];
        }
        self.compute(id, range.clone(), &mut out);
        self.values[index] = out;
        self.filled[index] = (self.age, range.start as u16, range.end as u16);
    }

    fn compute(&mut self, id: Id, range: Range<usize>, out: &mut [f32]) {
        if self.program.is_flat(id) {
            let value = self.flat(id);
            out[range].fill(value);
            return;
        }
        let program = self.program;
        let rows = Rows {
            start: self.rows.start + range.start as f64 * self.rows.step,
            step: self.rows.step,
        };
        let (x, z) = (f64::from(self.x), f64::from(self.z));
        match &program.ops[usize::from(id)] {
            Op::Noise {
                noise,
                xz,
                y,
                shift_x,
                shift_z,
            } => {
                let shift_x = shift_x.map_or(0.0, |id| f64::from(self.flat(id)));
                let shift_z = shift_z.map_or(0.0, |id| f64::from(self.flat(id)));
                let rows = Rows {
                    start: rows.start * y,
                    step: rows.step * y,
                };
                program.noises[usize::from(*noise)].column(
                    x * xz + shift_x,
                    rows,
                    z * xz + shift_z,
                    &mut out[range],
                );
            }
            Op::Blended(index) => {
                program.blended[usize::from(*index)].column(x, rows, z, &mut out[range]);
            }
            Op::Ramp {
                from,
                to,
                start,
                slope,
            } => {
                for (i, out) in out[range].iter_mut().enumerate() {
                    let y = (rows.start + i as f64 * rows.step) as i32;
                    *out = start + (y.clamp(*from, *to) - from) as f32 * slope;
                }
            }
            Op::Unary(kind, input) => {
                self.fill(*input, range.clone());
                let input = &self.values[usize::from(*input)][range.clone()];
                unary(*kind, input, &mut out[range]);
            }
            Op::Binary(kind, left, right) => self.compute_binary(*kind, *left, *right, range, out),
            Op::Clamp { input, min, max } => {
                self.fill(*input, range.clone());
                let input = &self.values[usize::from(*input)][range.clone()];
                for (out, value) in out[range].iter_mut().zip(input) {
                    *out = value.clamp(*min, *max);
                }
            }
            Op::Lerp {
                alpha,
                first,
                second,
            } => {
                self.fill(*alpha, range.clone());
                let alphas = &self.values[usize::from(*alpha)];
                let wanted = |skip: f32| hull(range.clone(), |i| alphas[i] != skip);
                let (from_first, from_second) = (wanted(1.0), wanted(0.0));
                self.fill(*first, from_first);
                self.fill(*second, from_second);
                let [alpha, first, second] =
                    [alpha, first, second].map(|id| &self.values[usize::from(*id)]);
                for i in range {
                    let alpha = alpha[i];
                    out[i] = if alpha == 0.0 {
                        first.get(i).copied().unwrap_or_default()
                    } else if alpha == 1.0 {
                        second.get(i).copied().unwrap_or_default()
                    } else {
                        first[i] + alpha * (second[i] - first[i])
                    };
                }
            }
            Op::Choose {
                input,
                min,
                max,
                inside,
                outside,
            } => {
                self.fill(*input, range.clone());
                let values = &self.values[usize::from(*input)];
                let within = |i: usize| values[i] >= *min && values[i] < *max;
                let inside_rows = hull(range.clone(), within);
                let outside_rows = hull(range.clone(), |i| !within(i));
                self.fill(*inside, inside_rows.clone());
                self.fill(*outside, outside_rows.clone());
                let values = &self.values[usize::from(*input)];
                if outside_rows.is_empty() {
                    out[range.clone()].copy_from_slice(&self.values[usize::from(*inside)][range]);
                } else if inside_rows.is_empty() {
                    out[range.clone()].copy_from_slice(&self.values[usize::from(*outside)][range]);
                } else {
                    let (inside, outside) = (
                        &self.values[usize::from(*inside)],
                        &self.values[usize::from(*outside)],
                    );
                    for i in range {
                        let within = values[i] >= *min && values[i] < *max;
                        out[i] = if within { inside[i] } else { outside[i] };
                    }
                }
            }
            Op::Select {
                input,
                thresholds,
                options,
            } => {
                self.fill(*input, range.clone());
                let mut values = [0.0f32; MAX_COLUMN];
                values[range.clone()]
                    .copy_from_slice(&self.values[usize::from(*input)][range.clone()]);
                for (option, id) in options.iter().enumerate() {
                    let wanted = hull(range.clone(), |i| select(thresholds, values[i]) == option);
                    if wanted.is_empty() {
                        continue;
                    }
                    self.fill(*id, wanted.clone());
                    let source = &self.values[usize::from(*id)];
                    for i in wanted {
                        if select(thresholds, values[i]) == option {
                            out[i] = source[i];
                        }
                    }
                }
            }
            Op::Curve(_)
            | Op::Interpolated { .. }
            | Op::TopSurface { .. }
            | Op::Constant(_)
            | Op::Shift { .. } => {
                for i in range {
                    out[i] = self.at(id, (self.rows.start + i as f64 * self.rows.step) as i32);
                }
            }
        }
    }

    fn compute_binary(
        &mut self,
        kind: BinaryKind,
        left: Id,
        right: Id,
        range: Range<usize>,
        out: &mut [f32],
    ) {
        self.fill(left, range.clone());
        let mut needed = range.clone();
        if self.sky < range.end {
            // In open air only the sign matters: the minimum of a negative
            // value and anything is negative, and so is a value lower than
            // the base noise can ever make up for.
            let program = self.program;
            let enough = match (kind, &program.ops[usize::from(right)]) {
                (BinaryKind::Min, _) => Some(0.0),
                (BinaryKind::Add, Op::Blended(noise)) => {
                    Some(-program.blended[usize::from(*noise)].bound())
                }
                _ => None,
            };
            if let Some(enough) = enough {
                let (sky, values) = (self.sky, &self.values[usize::from(left)]);
                needed = hull(range.clone(), |i| i < sky || values[i] >= enough);
                if needed != range {
                    out[range.clone()].copy_from_slice(&values[range.clone()]);
                    self.signs_from = self.signs_from.min(sky);
                }
            }
        }
        self.fill(right, needed.clone());
        let left = &self.values[usize::from(left)][needed.clone()];
        let right = &self.values[usize::from(right)][needed.clone()];
        let out = &mut out[needed];
        // One loop per kind, so each is vectorised on its own.
        match kind {
            BinaryKind::Add => zip(out, left, right, |a, b| a + b),
            BinaryKind::Sub => zip(out, left, right, |a, b| a - b),
            BinaryKind::Mul => zip(out, left, right, |a, b| a * b),
            BinaryKind::Div => zip(out, left, right, |a, b| if a == 0.0 { 0.0 } else { a / b }),
            BinaryKind::Min => zip(out, left, right, |a, b| if a < b { a } else { b }),
            BinaryKind::Max => zip(out, left, right, |a, b| if a > b { a } else { b }),
        }
    }
}

#[inline(always)]
fn zip(out: &mut [f32], left: &[f32], right: &[f32], f: impl Fn(f32, f32) -> f32) {
    for ((out, a), b) in out.iter_mut().zip(left).zip(right) {
        *out = f(*a, *b);
    }
}

#[inline(always)]
fn each(out: &mut [f32], input: &[f32], f: impl Fn(f32) -> f32) {
    for (out, value) in out.iter_mut().zip(input) {
        *out = f(*value);
    }
}

fn unary(kind: UnaryKind, input: &[f32], out: &mut [f32]) {
    match kind {
        UnaryKind::Abs => each(out, input, f32::abs),
        UnaryKind::Square => each(out, input, |v| v * v),
        UnaryKind::Cube => each(out, input, |v| v * v * v),
        UnaryKind::HalfNegative => each(out, input, |v| if v > 0.0 { v } else { v * 0.5 }),
        UnaryKind::QuarterNegative => each(out, input, |v| if v > 0.0 { v } else { v * 0.25 }),
        UnaryKind::Negate => each(out, input, |v| -v),
        other => each(out, input, |v| other.apply(v)),
    }
}

fn binary(kind: BinaryKind, left: f32, right: f32) -> f32 {
    match kind {
        BinaryKind::Add => left + right,
        BinaryKind::Sub => left - right,
        BinaryKind::Mul => left * right,
        BinaryKind::Div if left == 0.0 => 0.0,
        BinaryKind::Div => left / right,
        BinaryKind::Min => left.min(right),
        BinaryKind::Max => left.max(right),
    }
}

fn select(thresholds: &[f32], value: f32) -> usize {
    thresholds
        .iter()
        .position(|t| value < *t)
        .unwrap_or(thresholds.len())
}

/// The smallest range holding every index of `range` that is `wanted`.
fn hull(range: Range<usize>, wanted: impl Fn(usize) -> bool) -> Range<usize> {
    let Some(start) = range.clone().find(|i| wanted(*i)) else {
        return range.start..range.start;
    };
    let end = range
        .rev()
        .find(|i| wanted(*i))
        .map_or(start, |last| last + 1);
    start..end
}
