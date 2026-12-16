//! Perlin noise evaluated over whole vertical columns.
//!
//! Why: terrain needs tens of thousands of noise samples per chunk, and the
//! samples of one column share their x and z. For a fixed x and z, gradient
//! noise between two lattice layers is a smoothstep between two straight
//! lines in y, so each lattice layer is hashed once and every sample in the
//! column becomes a few multiplications the compiler can vectorise.
//! Done: layered Perlin noise, the y-smeared variant of the base terrain
//! noise and its three-way blend. Values equal `crate::vanilla::noise` up to
//! the rounding of the last few `f32` bits (tested), because sums are
//! collapsed in a different order.
//!
//! Sources: `crate::vanilla::noise` (RustMC's bit-exact reference).

use crate::vanilla::density::BlendedSet;
use crate::vanilla::noise::{GRADIENT, NoiseStack, lattice_floor, smoothstep, wrap};

/// Most samples in one column: every block of the world height.
pub const MAX_COLUMN: usize = 384;

/// The evenly spaced y values of a column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rows {
    pub start: f64,
    pub step: f64,
}

#[derive(Debug, Clone)]
struct Layer {
    perms: [u8; 256],
    offset: [f64; 3],
    frequency: f64,
    amplitude: f32,
    smear: Option<f64>,
}

/// A weighted sum of Perlin layers.
#[derive(Debug, Clone)]
pub struct ColumnNoise {
    layers: Vec<Layer>,
}

/// The line `offset + slope * y` one lattice layer contributes at fixed x, z.
#[derive(Debug, Clone, Copy, Default)]
struct Plane {
    offset: f32,
    slope: f32,
}

/// One layer's lattice cell around a fixed x and z.
struct Pillar<'a> {
    perms: &'a [u8; 256],
    x0: i32,
    x1: i32,
    z: i32,
    fx: f32,
    fz: f32,
    weights: [f32; 4],
}

impl<'a> Pillar<'a> {
    #[inline]
    fn new(layer: &'a Layer, x: f64, z: f64) -> Self {
        let x = wrap(x * layer.frequency) + layer.offset[0];
        let z = wrap(z * layer.frequency) + layer.offset[2];
        let (cell_x, cell_z) = (lattice_floor(x), lattice_floor(z));
        let (fx, fz) = (
            (x - f64::from(cell_x)) as f32,
            (z - f64::from(cell_z)) as f32,
        );
        let (sx, sz) = (smoothstep(fx), smoothstep(fz));
        Self {
            perms: &layer.perms,
            x0: i32::from(layer.perms[(cell_x & 255) as usize]),
            x1: i32::from(layer.perms[(cell_x.wrapping_add(1) & 255) as usize]),
            z: cell_z,
            fx,
            fz,
            weights: [
                (1.0 - sx) * (1.0 - sz),
                sx * (1.0 - sz),
                (1.0 - sx) * sz,
                sx * sz,
            ],
        }
    }

    #[inline]
    fn hash(&self, value: i32) -> i32 {
        i32::from(self.perms[(value & 255) as usize])
    }

    /// The contribution of lattice layer `y`.
    #[inline]
    fn plane(&self, y: i32) -> Plane {
        let near = self.hash(self.x0.wrapping_add(y));
        let far = self.hash(self.x1.wrapping_add(y));
        let gradient = |value: i32| GRADIENT[(self.hash(value) & 15) as usize];
        let corners = [
            (gradient(near.wrapping_add(self.z)), self.fx, self.fz),
            (gradient(far.wrapping_add(self.z)), self.fx - 1.0, self.fz),
            (
                gradient(near.wrapping_add(self.z).wrapping_add(1)),
                self.fx,
                self.fz - 1.0,
            ),
            (
                gradient(far.wrapping_add(self.z).wrapping_add(1)),
                self.fx - 1.0,
                self.fz - 1.0,
            ),
        ];
        let mut plane = Plane::default();
        for (weight, ((gx, gy, gz), dx, dz)) in self.weights.into_iter().zip(corners) {
            plane.offset += weight * (gx * dx + gz * dz);
            plane.slope += weight * gy;
        }
        plane
    }
}

/// How far the smeared variant lowers the y fraction the gradients see.
#[inline]
fn smear_offset(original_y: f64, fraction: f64, scale: f64) -> f64 {
    let limit = if original_y >= 0.0 && original_y < fraction {
        original_y
    } else {
        fraction
    };
    // `limit` is not negative, so truncation is the floor.
    f64::from((limit / scale + f64::from(1.0e-7_f32)) as i32) * scale
}

impl ColumnNoise {
    pub fn new(stack: &NoiseStack) -> Self {
        Self {
            layers: stack
                .layers
                .iter()
                .map(|layer| Layer {
                    perms: layer.noise.perms,
                    offset: [
                        layer.noise.offset_x,
                        layer.noise.offset_y,
                        layer.noise.offset_z,
                    ],
                    frequency: layer.frequency,
                    amplitude: layer.amplitude,
                    smear: layer.smear_y,
                })
                .collect(),
        }
    }

    /// The value at one point.
    pub fn get(&self, x: f64, y: f64, z: f64) -> f32 {
        let mut total = 0.0;
        for layer in &self.layers {
            let pillar = Pillar::new(layer, x, z);
            let scaled = y * layer.frequency;
            let wrapped = wrap(scaled) + layer.offset[1];
            let cell = lattice_floor(wrapped);
            let fraction = wrapped - f64::from(cell);
            let alpha = smoothstep(fraction as f32);
            let seen = match layer.smear {
                Some(scale) => (fraction - smear_offset(scaled, fraction, scale)) as f32,
                None => fraction as f32,
            };
            let (low, high) = (pillar.plane(cell), pillar.plane(cell.wrapping_add(1)));
            let bottom = low.offset + low.slope * seen;
            let top = high.offset + high.slope * (seen - 1.0);
            total += layer.amplitude * (bottom + alpha * (top - bottom));
        }
        total
    }

    /// Fills `out[i]` with the value at `(x, rows.start + i * rows.step, z)`.
    pub fn column(&self, x: f64, rows: Rows, z: f64, out: &mut [f32]) {
        out.fill(0.0);
        for layer in &self.layers {
            layer.add_column(x, rows, z, out);
        }
    }
}

impl Layer {
    fn add_column(&self, x: f64, rows: Rows, z: f64, out: &mut [f32]) {
        /// Samples handled at a time, so every array fits the first cache.
        const BATCH: usize = 32;
        let pillar = Pillar::new(self, x, z);
        let mut known = i32::MIN;
        let (mut low, mut high) = (Plane::default(), Plane::default());
        // Lattice coordinates of the whole column; wrapping is only needed
        // far outside any world.
        let (start, step) = (rows.start * self.frequency, rows.step * self.frequency);
        let end = start + step * out.len() as f64;
        let inside = wrap(start) == start && wrap(end) == end;
        for (batch, out) in out.chunks_mut(BATCH).enumerate() {
            let first = (batch * BATCH) as f64;
            let mut scaled: [f64; BATCH] =
                std::array::from_fn(|i| start + (first + i as f64) * step);
            let original = scaled;
            if !inside {
                scaled = scaled.map(wrap);
            }
            let mut cells = [0i32; BATCH];
            let mut fractions = [0.0f64; BATCH];
            for i in 0..BATCH {
                let position = scaled[i] + self.offset[1];
                let cell = lattice_floor(position);
                cells[i] = cell;
                fractions[i] = position - f64::from(cell);
            }
            let alpha = fractions.map(|fraction| fraction as f32);
            let mut seen = alpha;
            if let Some(scale) = self.smear {
                let inverse = 1.0 / scale;
                for i in 0..BATCH {
                    let (y, fraction) = (original[i], fractions[i]);
                    let limit = if y >= 0.0 && y < fraction {
                        y
                    } else {
                        fraction
                    };
                    let steps = (limit * inverse + f64::from(1.0e-7_f32)) as i32;
                    seen[i] = (fraction - f64::from(steps) * scale) as f32;
                }
            }
            let mut planes = [[0.0f32; BATCH]; 4];
            for i in 0..out.len() {
                let cell = cells[i];
                if cell != known {
                    low = if known.wrapping_add(1) == cell && known != i32::MIN {
                        high
                    } else {
                        pillar.plane(cell)
                    };
                    high = pillar.plane(cell.wrapping_add(1));
                    known = cell;
                }
                planes[0][i] = low.offset;
                planes[1][i] = low.slope;
                planes[2][i] = high.offset;
                planes[3][i] = high.slope;
            }
            for (i, out) in out.iter_mut().enumerate() {
                let bottom = planes[0][i] + planes[1][i] * seen[i];
                let top = planes[2][i] + planes[3][i] * (seen[i] - 1.0);
                *out += self.amplitude * (bottom + smoothstep(alpha[i]) * (top - bottom));
            }
        }
    }
}

/// The base terrain noise: two limit noises mixed by a main noise.
#[derive(Debug, Clone)]
pub struct BlendedNoise {
    min: ColumnNoise,
    max: ColumnNoise,
    main: ColumnNoise,
    xz: f64,
    y: f64,
    main_xz: f64,
    main_y: f64,
}

impl BlendedNoise {
    pub(crate) fn new(set: &BlendedSet) -> Self {
        Self {
            min: ColumnNoise::new(&set.min),
            max: ColumnNoise::new(&set.max),
            main: ColumnNoise::new(&set.main),
            xz: set.xz_multiplier,
            y: set.y_multiplier,
            main_xz: set.main_xz_multiplier,
            main_y: set.main_y_multiplier,
        }
    }

    /// No value lies further from zero than this.
    pub fn bound(&self) -> f32 {
        /// Gradient noise stays within this of zero per unit of amplitude.
        const PEAK: f32 = 1.05;
        let sum = |noise: &ColumnNoise| noise.layers.iter().map(|l| l.amplitude.abs()).sum::<f32>();
        sum(&self.min).max(sum(&self.max)) * PEAK
    }

    /// Fills `out` like [`ColumnNoise::column`], for block coordinates.
    pub fn column(&self, x: f64, rows: Rows, z: f64, out: &mut [f32]) {
        let scaled = |factor: f64| Rows {
            start: rows.start * factor,
            step: rows.step * factor,
        };
        self.main
            .column(x * self.main_xz, scaled(self.main_y), z * self.main_xz, out);
        // The main noise saturates over long runs, where only one of the two
        // limit noises is needed.
        let (mut low, mut high) = (usize::MAX, usize::MAX);
        let (mut low_end, mut high_end) = (0, 0);
        for (i, alpha) in out.iter_mut().enumerate() {
            *alpha = (*alpha + 0.5).clamp(0.0, 1.0);
            if *alpha < 1.0 {
                low = low.min(i);
                low_end = i + 1;
            }
            if *alpha > 0.0 {
                high = high.min(i);
                high_end = i + 1;
            }
        }
        let mut limits = [[0.0f32; MAX_COLUMN]; 2];
        for (noise, limit, start, end) in
            [(&self.min, 0, low, low_end), (&self.max, 1, high, high_end)]
        {
            if start < end {
                let rows = scaled(self.y);
                let rows = Rows {
                    start: rows.start + start as f64 * rows.step,
                    step: rows.step,
                };
                noise.column(
                    x * self.xz,
                    rows,
                    z * self.xz,
                    &mut limits[limit][start..end],
                );
            }
        }
        for (i, out) in out.iter_mut().enumerate() {
            *out = limits[0][i] + *out * (limits[1][i] - limits[0][i]);
        }
    }
}

#[cfg(test)]
mod tests;
