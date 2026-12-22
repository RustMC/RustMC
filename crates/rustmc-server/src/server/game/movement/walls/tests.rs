//! Tests of the wall checks.
//!
//! Why: every case below was sent to the official 26.3 server, and what it
//! allowed or undid has to come out the same (docs/provenance/movement-checks.md).

use std::collections::HashMap;

use super::*;

const TALL: f64 = 1.8;

fn tags() -> BlockTags {
    BlockTags::from_pairs(&[
        ("minecraft:causes_suffocation", &["minecraft:stone"]),
        (
            "minecraft:blocks_motion",
            &["minecraft:stone", "minecraft:oak_slab"],
        ),
        ("minecraft:slabs", &["minecraft:oak_slab"]),
        ("minecraft:stairs", &["minecraft:oak_stairs"]),
        ("minecraft:fences", &["minecraft:oak_fence"]),
        ("minecraft:doors", &["minecraft:oak_door"]),
    ])
}

/// Named blocks at some places, on a floor at height 0.
struct Scene<'a> {
    cells: HashMap<[i32; 3], &'a str>,
    tags: BlockTags,
    looked_at: usize,
}

impl Blocks for Scene<'_> {
    fn each_box(&mut self, cell: [i32; 3], take: &mut dyn FnMut(&Cuboid)) {
        self.looked_at += 1;
        let floor = (cell[1] < 0).then_some(STONE);
        if let Some(state) = self.cells.get(&cell).copied().or(floor) {
            known_shape(state, &self.tags).iter().for_each(take);
        }
    }
}

/// Whether a move is undone among `blocks`.
fn undone(blocks: &[([i32; 3], &str)], from: [f64; 3], by: [f64; 3], crosses: bool) -> bool {
    let mut scene = Scene {
        cells: blocks.iter().copied().collect(),
        tags: tags(),
        looked_at: 0,
    };
    let to = std::array::from_fn(|axis| from[axis] + by[axis]);
    is_blocked(from, to, TALL, crosses, &mut scene)
}

const STONE: &str = "minecraft:stone";
const WALL: [([i32; 3], &str); 2] = [([10, 0, 5], STONE), ([10, 1, 5], STONE)];

#[test]
fn walls_stop_players() {
    let step = |x: f64| undone(&WALL, [8.5, 0.0, 5.5], [x, 0.0, 0.0], false);
    for (x, expected) in [
        (1.19, false),
        (1.2, false),
        (1.21, true),
        (2.0, true),
        (2.71, true),
        (4.0, true),
    ] {
        assert_eq!(step(x), expected, "step {x}");
    }
    let creative = |x: f64| undone(&WALL, [8.5, 0.0, 5.5], [x, 0.0, 0.0], true);
    assert!(creative(2.0) && !creative(4.0));
    for (off, expected) in [(1.0e-7, false), (1.0e-5, true), (0.25, true)] {
        let into = undone(&WALL, [9.7, 0.0, 5.5], [off, 0.0, 0.0], false);
        assert_eq!(into, expected, "{off} into the wall");
        let down = undone(&[], [20.5, 0.0, 20.5], [0.0, -off, 0.0], false);
        assert_eq!(down, expected, "{off} into the floor");
    }
}

#[test]
fn who_is_in_a_wall_can_move_on() {
    assert!(!undone(&WALL, [10.5, 0.0, 5.5], [-1.0, 0.0, 0.0], false));
    assert!(!undone(&WALL, [10.3, 0.0, 5.5], [0.2, 0.0, 0.0], false));
}

#[test]
fn corners_cannot_be_cut() {
    let corner = [
        ([10, 0, 5], STONE),
        ([10, 1, 5], STONE),
        ([11, 0, 4], STONE),
        ([11, 1, 4], STONE),
    ];
    for (x, z) in [(1.0, 1.0), (1.2, 1.2), (0.3, 1.0), (1.0, 0.3)] {
        assert!(
            undone(&corner, [9.5, 0.0, 4.5], [x, 0.0, z], false),
            "{x} {z}"
        );
    }
}

#[test]
fn steps_ledges_and_fences_are_passed_as_on_the_official_server() {
    let stairs = "minecraft:oak_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]";
    let slab = "minecraft:oak_slab[type=bottom,waterlogged=false]";
    let fence =
        "minecraft:oak_fence[east=false,north=false,south=false,waterlogged=false,west=false]";
    let door = "minecraft:oak_door[facing=east,half=lower,hinge=left,open=false,powered=false]";
    let ground = [9.5, 0.0, 5.5];
    let top = [10.5, 1.0, 5.5];
    for (block, from, by, expected) in [
        (STONE, ground, [0.5, 0.5], true),
        (STONE, ground, [0.5, 1.0], false),
        (STONE, ground, [1.0, 1.0], false),
        (STONE, ground, [1.5, 1.0], false),
        (STONE, ground, [0.5, 1.2], false),
        (STONE, ground, [1.0, 0.9], true),
        (STONE, top, [1.0, -1.0], false),
        (STONE, top, [1.0, -0.4], false),
        (STONE, top, [1.0, -0.6], false),
        (STONE, top, [0.5, -1.0], true),
        (STONE, top, [0.9, -1.0], false),
        (STONE, top, [3.0, -1.0], false),
        (slab, ground, [0.5, 0.5], false),
        (slab, ground, [1.0, 0.5], false),
        (slab, ground, [0.4, 0.3], true),
        (stairs, ground, [0.5, 0.5], false),
        (stairs, ground, [1.0, 1.0], false),
        (stairs, ground, [1.2, 1.0], false),
        (fence, [9.5, 1.0, 5.5], [0.9, 0.0], true),
        (fence, [9.5, 1.25, 5.5], [0.9, 0.0], true),
        (fence, [9.5, 1.49, 5.5], [0.9, 0.0], true),
        (fence, [9.5, 1.5, 5.5], [0.9, 0.0], false),
        (door, ground, [0.3, 0.0], true),
        (door, ground, [2.0, 0.0], true),
        ("minecraft:cobweb", ground, [1.0, 0.0], false),
        ("minecraft:cobweb", ground, [2.0, 0.0], false),
    ] {
        let [x, y] = by;
        let got = undone(&[([10, 0, 5], block)], from, [x, y, 0.0], false);
        assert_eq!(got, expected, "{block} from {from:?} by {by:?}");
    }
}

/// The official server does not look at how far up or down a move went.
#[test]
fn a_free_place_above_a_ceiling_can_be_reached() {
    let ceiling = [([47, 3, 6], STONE)];
    assert!(!undone(&ceiling, [47.5, 0.0, 6.5], [0.0, 1.2, 0.0], false));
    assert!(undone(&ceiling, [47.5, 0.0, 6.5], [0.0, 2.0, 0.0], false));
    assert!(!undone(&ceiling, [47.5, 0.0, 6.5], [0.0, 4.0, 0.0], false));
}

#[test]
fn a_block_beside_or_under_a_player_holds_them() {
    let near = |x: f64, y: f64| {
        is_near_block([x, y, 5.5], TALL, |bx, by, _| {
            let block = (bx, by) == (10, 0);
            Some(if block { STONE } else { "minecraft:air" })
        })
    };
    assert!(near(9.65, 0.5) && !near(9.6, 0.5));
    assert!(near(10.5, 1.6) && !near(10.5, 1.7));
    assert!(
        is_near_block([0.5; 3], TALL, |_, _, _| None),
        "nothing loaded"
    );
}

/// A client chooses how far it moves and how often, so the work must not grow
/// with the space between the two places.
#[test]
fn a_long_move_looks_only_along_its_way() {
    let mut scene = Scene {
        cells: HashMap::new(),
        tags: tags(),
        looked_at: 0,
    };
    // The longest move that `pace` lets pass, across all three axes.
    let far = 500_f64.sqrt() / 3_f64.sqrt();
    assert!(!is_blocked(
        [0.5; 3],
        [0.5 + far; 3],
        TALL,
        false,
        &mut scene
    ));
    assert!(scene.looked_at < 400, "{} cells", scene.looked_at);
}
