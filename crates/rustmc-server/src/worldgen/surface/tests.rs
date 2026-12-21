//! Unit tests for settling surface rules ahead of time. Whole chunks are
//! compared with the reference generator in `terrain::tests`.
//!
//! Why: skipping rules is fast only as long as none was needed.

use super::*;

const DIRT: State = 10;
const DEEPSLATE: State = 11;
const SAND: State = 12;

fn depth_test(spread: i32) -> Test {
    Test::StoneDepth {
        offset: 0,
        add_depth: true,
        spread,
        ceiling: false,
    }
}

fn when(test: Test, then: Step) -> Step {
    Step::If(test, Box::new(then))
}

fn rules() -> Step {
    Step::All(vec![
        when(
            Test::AboveEstimate,
            Step::All(vec![
                when(Test::Biome(1 << 3), when(depth_test(30), Step::Place(SAND))),
                when(depth_test(0), Step::Place(DIRT)),
            ]),
        ),
        when(
            Test::Fade {
                random: 0,
                from: 0,
                to: 8,
            },
            Step::Place(DEEPSLATE),
        ),
    ])
}

fn row(y: i32) -> usize {
    (y - MIN_Y) as usize
}

#[test]
fn rows_below_the_surface_depend_on_height_alone() {
    let (rows, biomes) = table(&rules(), Place::Below, 1);
    assert_eq!(biomes, 0, "no biome has rules down there");
    assert!(matches!(rows[row(0)], Deep::State(DEEPSLATE)));
    assert!(matches!(rows[row(4)], Deep::Ask), "the fade is random");
    assert!(matches!(rows[row(8)], Deep::State(1)));
}

#[test]
fn inner_rows_ask_only_biomes_with_rules_reaching_deep() {
    let (rows, biomes) = table(&rules(), Place::Inside, 1);
    assert_eq!(biomes, 1 << 3, "its rule looks up to thirty blocks down");
    assert!(
        matches!(rows[row(100)], Deep::State(1)),
        "the dirt rule ends at the surface depth"
    );
}
