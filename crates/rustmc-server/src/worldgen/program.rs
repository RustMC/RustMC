//! Terrain formulas compiled to a flat list of column operations.
//!
//! Why: the data pack describes terrain as a deep tree of functions. Walking
//! that tree for every block is what makes generation slow. Here the tree is
//! flattened once, equal parts are shared, parts that do not depend on y are
//! worked out once per column, and everything else runs over a whole column
//! of samples at a time.
//! Done: every function the Overworld uses, column evaluation limited to the
//! rows that matter, bounds of a formula over a cell so that fully solid and
//! fully empty cells need no per-block work.
//! Not done: functions only other dimensions use are refused when loading.
//!
//! Sources: `crate::vanilla::density` (RustMC's reference evaluator).

use std::collections::HashMap;
use std::rc::Rc;

use super::noise::{BlendedNoise, ColumnNoise};
use crate::vanilla::density::{
    Axis, BinaryKind, Density, Node, ShiftKind, Spline, Tiling, UnaryKind,
};
use crate::vanilla::noise::NoiseStack;

/// Index of an operation.
pub type Id = u16;

/// A cubic spline over another operation's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    Constant(f32),
    Points {
        coordinate: Id,
        locations: Vec<f32>,
        derivatives: Vec<f32>,
        values: Vec<Curve>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Constant(f32),
    Noise {
        noise: u16,
        xz: f64,
        y: f64,
        shift_x: Option<Id>,
        shift_z: Option<Id>,
    },
    /// The horizontal offset noises, sampled at a quarter of the position.
    Shift {
        noise: u16,
        swapped: bool,
    },
    /// A straight ramp in y, clamped at both ends.
    Ramp {
        from: i32,
        to: i32,
        start: f32,
        slope: f32,
    },
    Unary(UnaryKind, Id),
    Binary(BinaryKind, Id, Id),
    Clamp {
        input: Id,
        min: f32,
        max: f32,
    },
    Lerp {
        alpha: Id,
        first: Id,
        second: Id,
    },
    /// One of two operations by whether `input` lies in a half-open range.
    Choose {
        input: Id,
        min: f32,
        max: f32,
        inside: Id,
        outside: Id,
    },
    /// One of several operations by thresholds on `input`.
    Select {
        input: Id,
        thresholds: Vec<f32>,
        options: Vec<Id>,
    },
    Curve(Curve),
    /// Trilinear interpolation of `input` between cell corners.
    Interpolated {
        input: Id,
        slot: u16,
    },
    Blended(u16),
    /// The highest multiple of `cell` below `upper` where `density` is
    /// positive, or `lower`.
    TopSurface {
        density: Id,
        upper: Id,
        lower: i32,
        cell: i32,
    },
}

/// A set of compiled formulas sharing their common parts.
#[derive(Debug, Default)]
pub struct Program {
    pub ops: Vec<Op>,
    /// Whether an operation's value is the same for every y.
    flat: Vec<bool>,
    noises: Vec<ColumnNoise>,
    blended: Vec<BlendedNoise>,
    /// Inputs of the interpolated operations, by slot.
    pub interpolated: Vec<Id>,
    /// Flat operations worth keeping between chunks: those a y-dependent
    /// operation or a root reads, in a fixed order.
    pub kept: Vec<Id>,
}

/// Interpolation cell size the engine supports: 4 blocks wide, 8 high.
pub const CELL_WIDTH: i32 = 4;
pub const CELL_HEIGHT: i32 = 8;

/// Flattens [`Density`] graphs into one [`Program`].
#[derive(Default)]
pub struct Compiler {
    program: Program,
    by_text: HashMap<String, Id>,
    by_node: HashMap<*const Node, Id>,
    by_stack: HashMap<*const NoiseStack, u16>,
    /// Keeps every compiled graph alive so node addresses stay unique.
    alive: Vec<Density>,
}

impl Compiler {
    fn push(&mut self, op: Op, flat: bool) -> Id {
        // Equal operations over equal inputs are the same operation.
        let text = format!("{op:?}");
        if let Some(id) = self.by_text.get(&text) {
            return *id;
        }
        let id = self.program.ops.len() as Id;
        self.program.ops.push(op);
        self.program.flat.push(flat);
        self.by_text.insert(text, id);
        id
    }

    fn flat(&self, id: Id) -> bool {
        self.program.flat[usize::from(id)]
    }

    fn noise(&mut self, stack: &Rc<NoiseStack>) -> u16 {
        let next = self.program.noises.len() as u16;
        *self.by_stack.entry(Rc::as_ptr(stack)).or_insert_with(|| {
            self.program.noises.push(ColumnNoise::new(stack));
            next
        })
    }

    /// Compiles one formula and returns the operation holding its value.
    pub fn add(&mut self, density: &Density) -> Result<Id, String> {
        self.alive.push(density.clone());
        let id = self.compile(density)?;
        self.keep(id);
        Ok(id)
    }

    fn compile(&mut self, density: &Density) -> Result<Id, String> {
        let key = Rc::as_ptr(&density.0);
        if let Some(id) = self.by_node.get(&key) {
            return Ok(*id);
        }
        let id = self.compile_node(&density.0)?;
        self.by_node.insert(key, id);
        Ok(id)
    }

    fn compile_node(&mut self, node: &Node) -> Result<Id, String> {
        Ok(match node {
            Node::Constant(value) => self.push(Op::Constant(*value), true),
            Node::BlendAlpha => self.push(Op::Constant(1.0), true),
            Node::BlendOffset | Node::Beardifier => self.push(Op::Constant(0.0), true),
            Node::Cache { input, .. } | Node::BlendDensity(input) => self.compile(input)?,
            Node::Noise {
                stack,
                xz_scale,
                y_scale,
                shift_x,
                shift_y,
                shift_z,
            } => {
                if self.constant(shift_y)? != Some(0.0) {
                    return Err("noise with a vertical shift".to_owned());
                }
                let shift = |this: &mut Self, shift: &Density| -> Result<Option<Id>, String> {
                    if this.constant(shift)? == Some(0.0) {
                        return Ok(None);
                    }
                    let id = this.compile(shift)?;
                    if this.flat(id) {
                        Ok(Some(id))
                    } else {
                        Err("noise shifted by a y-dependent function".to_owned())
                    }
                };
                let (shift_x, shift_z) = (shift(self, shift_x)?, shift(self, shift_z)?);
                let noise = self.noise(stack);
                let op = Op::Noise {
                    noise,
                    xz: *xz_scale,
                    y: *y_scale,
                    shift_x,
                    shift_z,
                };
                self.push(op, *y_scale == 0.0)
            }
            Node::ShiftNoise { kind, stack, .. } => {
                let swapped = match kind {
                    ShiftKind::Xy => false,
                    ShiftKind::Z => true,
                    ShiftKind::X => return Err("three-dimensional shift noise".to_owned()),
                };
                let noise = self.noise(stack);
                self.push(Op::Shift { noise, swapped }, true)
            }
            Node::Axial {
                axis,
                tiling,
                from_coordinate,
                coordinate_range,
                from_value,
                coordinate_factor,
            } => {
                if *axis != Axis::Y || *tiling != Tiling::ClampToEdge || *coordinate_range < 0 {
                    return Err("a ramp other than a rising clamped y ramp".to_owned());
                }
                let op = Op::Ramp {
                    from: *from_coordinate,
                    to: from_coordinate.saturating_add(*coordinate_range),
                    start: *from_value,
                    slope: *coordinate_factor,
                };
                self.push(op, false)
            }
            Node::Unary(kind, input) => {
                let input = self.compile(input)?;
                self.push(Op::Unary(*kind, input), self.flat(input))
            }
            Node::Binary(kind, left, right) => {
                let (left, right) = (self.compile(left)?, self.compile(right)?);
                let constant = |this: &Self, id: Id| match this.program.ops[usize::from(id)] {
                    Op::Constant(value) => Some(value),
                    _ => None,
                };
                match (kind, constant(self, left), constant(self, right)) {
                    (BinaryKind::Add, _, Some(0.0)) => left,
                    (BinaryKind::Add, Some(0.0), _) => right,
                    (_, Some(a), Some(b)) => self.push(Op::Constant(kind.apply(a, b)), true),
                    _ => {
                        let flat = self.flat(left) && self.flat(right);
                        self.push(Op::Binary(*kind, left, right), flat)
                    }
                }
            }
            Node::Clamp { input, min, max } => {
                let input = self.compile(input)?;
                self.push(
                    Op::Clamp {
                        input,
                        min: *min,
                        max: *max,
                    },
                    self.flat(input),
                )
            }
            Node::Lerp {
                alpha,
                first,
                second,
            } => {
                let alpha = self.compile(alpha)?;
                let (first, second) = (self.compile(first)?, self.compile(second)?);
                match self.program.ops[usize::from(alpha)] {
                    Op::Constant(0.0) => first,
                    Op::Constant(1.0) => second,
                    _ => {
                        let flat = self.flat(alpha) && self.flat(first) && self.flat(second);
                        self.push(
                            Op::Lerp {
                                alpha,
                                first,
                                second,
                            },
                            flat,
                        )
                    }
                }
            }
            Node::RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => {
                let input = self.compile(input)?;
                let inside = self.compile(when_in_range)?;
                let outside = self.compile(when_out_of_range)?;
                let flat = self.flat(input) && self.flat(inside) && self.flat(outside);
                let op = Op::Choose {
                    input,
                    min: *min_inclusive,
                    max: *max_exclusive,
                    inside,
                    outside,
                };
                self.push(op, flat)
            }
            Node::IntervalSelect {
                input,
                thresholds,
                functions,
            } => {
                let input = self.compile(input)?;
                let options = functions
                    .iter()
                    .map(|f| self.compile(f))
                    .collect::<Result<Vec<_>, _>>()?;
                let flat = self.flat(input) && options.iter().all(|id| self.flat(*id));
                self.push(
                    Op::Select {
                        input,
                        thresholds: thresholds.to_vec(),
                        options,
                    },
                    flat,
                )
            }
            Node::Spline(spline) => {
                let mut flat = true;
                let curve = self.curve(spline, &mut flat)?;
                self.push(Op::Curve(curve), flat)
            }
            Node::Interpolated {
                input,
                cell_size_xz,
                cell_size_y,
                ..
            } => {
                if (*cell_size_xz, *cell_size_y) != (CELL_WIDTH, CELL_HEIGHT) {
                    return Err(format!(
                        "interpolation cells of {cell_size_xz}x{cell_size_y}"
                    ));
                }
                let input = self.compile(input)?;
                let slot = match self.program.interpolated.iter().position(|id| *id == input) {
                    Some(slot) => slot,
                    None => {
                        self.keep(input);
                        self.program.interpolated.push(input);
                        self.program.interpolated.len() - 1
                    }
                };
                self.push(
                    Op::Interpolated {
                        input,
                        slot: slot as u16,
                    },
                    false,
                )
            }
            Node::Blended(set) => {
                self.program.blended.push(BlendedNoise::new(set));
                let index = self.program.blended.len() as u16 - 1;
                self.push(Op::Blended(index), false)
            }
            Node::FindTopSurface {
                density,
                upper_bound,
                lower_bound,
                cell_height,
            } => {
                let (density, upper) = (self.compile(density)?, self.compile(upper_bound)?);
                let op = Op::TopSurface {
                    density,
                    upper,
                    lower: *lower_bound,
                    cell: *cell_height,
                };
                self.push(op, true)
            }
            _ => return Err("a function the Overworld does not use".to_owned()),
        })
    }

    fn constant(&mut self, density: &Density) -> Result<Option<f32>, String> {
        let id = self.compile(density)?;
        Ok(match self.program.ops[usize::from(id)] {
            Op::Constant(value) => Some(value),
            _ => None,
        })
    }

    fn curve(&mut self, spline: &Spline, flat: &mut bool) -> Result<Curve, String> {
        Ok(match spline {
            Spline::Constant(value) => Curve::Constant(*value),
            Spline::Multipoint {
                coordinate,
                locations,
                derivatives,
                values,
            } => {
                let coordinate = self.compile(coordinate)?;
                *flat &= self.flat(coordinate);
                Curve::Points {
                    coordinate,
                    locations: locations.to_vec(),
                    derivatives: derivatives.to_vec(),
                    values: values
                        .iter()
                        .map(|v| self.curve(v, flat))
                        .collect::<Result<_, _>>()?,
                }
            }
        })
    }

    /// Marks the flat operations `id` needs as worth keeping.
    fn keep(&mut self, id: Id) {
        let index = usize::from(id);
        if self.program.flat[index] {
            if !matches!(self.program.ops[index], Op::Constant(_))
                && !self.program.kept.contains(&id)
            {
                self.program.kept.push(id);
            }
            return;
        }
        for input in self.program.inputs(id) {
            self.keep(input);
        }
    }

    pub fn finish(self) -> Result<Program, String> {
        if self.program.ops.len() > usize::from(Id::MAX) {
            return Err("too many operations".to_owned());
        }
        Ok(self.program)
    }
}

impl Curve {
    fn inputs(&self, out: &mut Vec<Id>) {
        if let Self::Points {
            coordinate, values, ..
        } = self
        {
            out.push(*coordinate);
            for value in values {
                value.inputs(out);
            }
        }
    }

    fn sample(&self, value_of: &mut impl FnMut(Id) -> f32) -> f32 {
        let (coordinate, locations, derivatives, values) = match self {
            Self::Constant(value) => return *value,
            Self::Points {
                coordinate,
                locations,
                derivatives,
                values,
            } => (value_of(*coordinate), locations, derivatives, values),
        };
        let after = locations.partition_point(|location| *location <= coordinate);
        let last = locations.len() - 1;
        let edge = |index: usize, value: f32| {
            let derivative = derivatives[index];
            if derivative == 0.0 {
                value
            } else {
                value + derivative * (coordinate - locations[index])
            }
        };
        if after == 0 {
            return edge(0, values[0].sample(value_of));
        }
        if after > last {
            return edge(last, values[last].sample(value_of));
        }
        let (from, to) = (after - 1, after);
        let width = locations[to] - locations[from];
        let t = (coordinate - locations[from]) / width;
        let (a, b) = (values[from].sample(value_of), values[to].sample(value_of));
        let rise = b - a;
        let first = derivatives[from] * width - rise;
        let second = -derivatives[to] * width + rise;
        a + t * rise + t * (1.0 - t) * (first + t * (second - first))
    }
}

impl Program {
    /// The operations `id` reads directly.
    fn inputs(&self, id: Id) -> Vec<Id> {
        match &self.ops[usize::from(id)] {
            Op::Constant(_) | Op::Shift { .. } | Op::Ramp { .. } | Op::Blended(_) => Vec::new(),
            Op::Noise {
                shift_x, shift_z, ..
            } => shift_x.iter().chain(shift_z).copied().collect(),
            Op::Unary(_, input) | Op::Clamp { input, .. } | Op::Interpolated { input, .. } => {
                vec![*input]
            }
            Op::Binary(_, left, right) => vec![*left, *right],
            Op::Lerp {
                alpha,
                first,
                second,
            } => vec![*alpha, *first, *second],
            Op::Choose {
                input,
                inside,
                outside,
                ..
            } => vec![*input, *inside, *outside],
            Op::Select { input, options, .. } => {
                let mut inputs = vec![*input];
                inputs.extend(options);
                inputs
            }
            Op::Curve(curve) => {
                let mut inputs = Vec::new();
                curve.inputs(&mut inputs);
                inputs
            }
            Op::TopSurface { density, upper, .. } => vec![*density, *upper],
        }
    }

    pub fn is_flat(&self, id: Id) -> bool {
        self.flat[usize::from(id)]
    }
}

mod column;

pub use column::Column;

#[cfg(test)]
mod tests;
