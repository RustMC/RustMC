//! Unit tests for biome placement.
//!
//! Why: the quick search must find what a search through the whole table finds.

use super::*;

fn param(min: i64, max: i64) -> Param {
    Param { min, max }
}

/// A pseudo-random table with few distinct depth intervals and many ties.
fn table() -> Vec<(String, ParameterPoint)> {
    let mut state = 1u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % bound
    };
    (0..600)
        .map(|i| {
            let mut span = || {
                let low = next(40) as i64 * 500 - 10_000;
                param(low, low + next(6) as i64 * 500)
            };
            let (t, h, c, e, w) = (span(), span(), span(), span(), span());
            let depth = [param(0, 0), param(10_000, 10_000), param(2_000, 9_000)][i % 3];
            let point = ParameterPoint {
                temperature: t,
                humidity: h,
                continentalness: c,
                erosion: e,
                depth,
                weirdness: w,
                offset: if i % 50 == 0 { 3_750 } else { 0 },
            };
            (format!("minecraft:biome_{}", i % 40), point)
        })
        .collect()
}

#[test]
fn columns_match_a_full_scan_of_the_table() {
    let entries = table();
    let table = BiomeTable::new(&entries).expect("table");
    let mut hints = Hints::default();
    for i in 0..400i32 {
        let target: Fixed =
            std::array::from_fn(|d| (i * 7_919 + d as i32 * 3_571).rem_euclid(24_000) - 12_000);
        let depths: Vec<i32> = (0..24).map(|y| 14_000 - y * 1_250 + i).collect();
        let mut out = vec![0; depths.len()];
        table.column(&target, &depths, &mut hints, &mut out);
        for (depth, biome) in depths.iter().zip(out) {
            let [t, h, c, e, w] = target.map(i64::from);
            let full = [t, h, c, e, i64::from(*depth), w];
            let best = entries
                .iter()
                .enumerate()
                .min_by_key(|(index, (_, point))| (point.fitness(&full), *index))
                .expect("row");
            assert_eq!(
                table.names[usize::from(biome)],
                best.1.0,
                "column {i} depth {depth}"
            );
        }
    }
}

#[test]
fn the_blur_stays_within_the_neighbouring_cells_and_is_stable() {
    let blur = Blur::new(2026);
    let mut moved = 0;
    for x in -40..40 {
        let (cx, cy, cz) = blur.cell(x, 70, x * 3);
        assert!(
            (cx - (x >> 2)).abs() <= 1 && (cy - 17).abs() <= 1 && (cz - ((x * 3) >> 2)).abs() <= 1
        );
        assert_eq!(blur.cell(x, 70, x * 3), (cx, cy, cz));
        moved += i32::from(cx != x >> 2);
    }
    assert!(moved > 0, "borders are not straight");
}
