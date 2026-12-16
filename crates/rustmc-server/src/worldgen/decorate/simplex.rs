//! Two-dimensional simplex noise and the fixed noises built on it.
//!
//! Why: how many flowers, bamboo stalks or kelp plants a chunk gets, and how
//! cold a high column is, follow slowly changing noises that are the same in
//! every world.
//! Done: the biome-info, temperature and frozen-ocean noises with their fixed
//! seeds. Not done: nothing known.
//!
//! Sources: Stefan Gustavson, "Simplex noise demystified" (public domain);
//! minecraft.wiki `Biome` (temperature and its height change), `Noise`.

use std::sync::OnceLock;

use crate::vanilla::random::LegacyRandom;

/// Seeds of the three fixed noises.
const TEMPERATURE_SEED: i64 = 1234;
const FROZEN_SEED: i64 = 3456;
const BIOME_INFO_SEED: i64 = 2345;

/// Skews the plane onto triangles and back: (√3-1)/2 and (3-√3)/6.
const SKEW: f64 = 0.366_025_403_784_438_6;
const UNSKEW: f64 = 0.211_324_865_405_187_13;
/// Brings the sum of three corners to about -1..1.
const SCALE: f64 = 70.0;

const GRADIENTS: [(f64, f64); 16] = [
    (1.0, 1.0),
    (-1.0, 1.0),
    (1.0, -1.0),
    (-1.0, -1.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (1.0, 1.0),
    (0.0, -1.0),
    (-1.0, 1.0),
    (0.0, -1.0),
];
/// Simplex gradients are picked modulo twelve.
const GRADIENT_COUNT: u32 = 12;

/// Java's `nextDouble` on the 48-bit generator.
fn next_double(random: &mut LegacyRandom) -> f64 {
    const UNIT: f64 = 1.0 / (1u64 << 53) as f64;
    let high = i64::from(random.next_bits(26)) << 27;
    (high + i64::from(random.next_bits(27))) as f64 * UNIT
}

/// One octave.
struct Simplex([u8; 256]);

impl Simplex {
    fn new(random: &mut LegacyRandom) -> Self {
        // Three offsets are drawn first; the flat noise does not use them.
        for _ in 0..3 {
            next_double(random);
        }
        let mut table: [u8; 256] = std::array::from_fn(|i| i as u8);
        for i in 0..table.len() {
            let other = i + random.next_int_bounded((table.len() - i) as i32) as usize;
            table.swap(i, other);
        }
        Self(table)
    }

    fn hash(&self, at: i32) -> u32 {
        u32::from(self.0[(at & 255) as usize])
    }

    fn get(&self, x: f64, y: f64) -> f64 {
        let skew = (x + y) * SKEW;
        let (i, j) = ((x + skew).floor(), (y + skew).floor());
        let unskew = (i + j) * UNSKEW;
        let (x0, y0) = (x - (i - unskew), y - (j - unskew));
        let (di, dj) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let (i, j) = (i as i32, j as i32);
        let corner = |di: i32, dj: i32, x: f64, y: f64| {
            let hash = self.hash(
                i.wrapping_add(di)
                    .wrapping_add(self.hash(j.wrapping_add(dj)) as i32),
            );
            let near = 0.5 - x * x - y * y;
            if near < 0.0 {
                return 0.0;
            }
            let (gx, gy) = GRADIENTS[(hash % GRADIENT_COUNT) as usize];
            near * near * near * near * (gx * x + gy * y)
        };
        let last = 2.0 * UNSKEW - 1.0;
        SCALE
            * (corner(0, 0, x0, y0)
                + corner(
                    di,
                    dj,
                    x0 - f64::from(di) + UNSKEW,
                    y0 - f64::from(dj) + UNSKEW,
                )
                + corner(1, 1, x0 + last, y0 + last))
    }
}

/// Octaves from the finest (frequency 1) to the coarsest, each half the
/// frequency and twice the weight of the one before.
struct Octaves(Vec<Simplex>);

impl Octaves {
    fn new(seed: i64, count: usize) -> Self {
        let mut random = LegacyRandom::new(seed);
        Self((0..count).map(|_| Simplex::new(&mut random)).collect())
    }

    fn get(&self, x: f64, z: f64) -> f64 {
        let (mut sum, mut frequency) = (0.0, 1.0);
        let mut weight = 1.0 / ((1u32 << self.0.len()) - 1) as f64;
        for octave in &self.0 {
            sum += octave.get(x * frequency, z * frequency) * weight;
            frequency /= 2.0;
            weight *= 2.0;
        }
        sum
    }
}

/// The noise plant counts follow, about -1..1.
pub fn biome_info(x: f64, z: f64) -> f64 {
    static NOISE: OnceLock<Octaves> = OnceLock::new();
    NOISE
        .get_or_init(|| Octaves::new(BIOME_INFO_SEED, 1))
        .get(x, z)
}

/// The small ripple of temperature in high places.
pub fn temperature(x: f64, z: f64) -> f64 {
    static NOISE: OnceLock<Octaves> = OnceLock::new();
    NOISE
        .get_or_init(|| Octaves::new(TEMPERATURE_SEED, 1))
        .get(x, z)
}

/// The patches of open water in frozen oceans.
pub fn frozen(x: f64, z: f64) -> f64 {
    static NOISE: OnceLock<Octaves> = OnceLock::new();
    NOISE.get_or_init(|| Octaves::new(FROZEN_SEED, 3)).get(x, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noises_are_smooth_and_bounded() {
        let mut spread = 0.0f64;
        for i in 0..4000 {
            let (x, z) = (f64::from(i) * 0.37 - 700.0, f64::from(i % 91) * 1.3);
            for noise in [biome_info, temperature, frozen] {
                let here = noise(x, z);
                assert!(here.abs() <= 1.0, "{here}");
                assert!((noise(x + 1e-4, z) - here).abs() < 1e-2, "continuous");
                spread = spread.max(here.abs());
            }
        }
        assert!(spread > 0.7, "the noise uses its range: {spread}");
    }
}
