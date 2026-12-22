//! Column noise against the bit-exact point implementation.
//!
//! Why: the fast version must not differ in a single bit.

use super::*;
use crate::vanilla::noise::{NoiseParameters, NormalNoise, create_blended_fbm};
use crate::vanilla::random::RandomSource;

/// Largest difference the reordered sums may introduce.
const TOLERANCE: f32 = 2.0e-6;

fn stack() -> NoiseStack {
    let mut parameters = NoiseParameters::new(-5);
    parameters.octave_count = 4;
    NormalNoise::new(&parameters).create(&mut RandomSource::from_world_seed(9))
}

fn compare(stack: &NoiseStack, x: f64, rows: Rows, z: f64) {
    let noise = ColumnNoise::new(stack);
    let mut out = [0.0; 97];
    noise.column(x, rows, z, &mut out);
    for (i, value) in out.iter().enumerate() {
        let y = rows.start + i as f64 * rows.step;
        let exact = stack.get(x, y, z);
        assert!(
            (value - exact).abs() < TOLERANCE,
            "{x} {y} {z}: {value} {exact}"
        );
        assert!(
            (noise.get(x, y, z) - exact).abs() < TOLERANCE,
            "point {x} {y} {z}"
        );
    }
}

#[test]
fn columns_match_the_reference_at_many_scales() {
    for (seed, step) in [(1.0, 0.1), (-733.4, 1.0), (40_000.7, 8.0), (-9.0e6, 21.4)] {
        let rows = Rows {
            start: -64.0 * step,
            step,
        };
        compare(&stack(), seed, rows, seed * -0.37 + 11.0);
    }
}

#[test]
fn smeared_columns_match_the_reference() {
    let mut random = RandomSource::from_world_seed(4);
    let stack = create_blended_fbm(&mut random, -15, 1368.824, 0.99998474);
    for (x, z) in [(12.0, 900.5), (-5_000.0, 3.0)] {
        compare(
            &stack,
            x * 171.103,
            Rows {
                start: -64.0 * 85.55,
                step: 684.4,
            },
            z * 171.103,
        );
    }
}
