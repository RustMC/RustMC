//! Where players appear, compared with what the official 26.3 server did
//! (docs/provenance/world-spawn.md).

use std::collections::HashSet;

use super::super::fluids::tests::{fill_floor, make_game, minimal_tables, set_named};
use super::*;

/// Chunks around a spawn at 0 0.
const CHUNKS: [(i32, i32); 4] = [(-1, -1), (-1, 0), (0, -1), (0, 0)];

fn world() -> Game {
    let (mut game, _) = make_game(minimal_tables(), BlockTags::for_tests(), &CHUNKS);
    game.world_spawn = Some([0, 90, 0]);
    game
}

#[test]
fn players_are_spread_over_the_whole_square_and_no_further() {
    let mut game = world();
    fill_floor(&mut game, 69, -16..16, -16..16);
    let mut seen = HashSet::new();
    for _ in 0..6_000 {
        let [x, y, z] = game.arrival(GameMode::Survival);
        assert_eq!(y, 70.0);
        assert!((-9.5..=10.5).contains(&x) && (-9.5..=10.5).contains(&z));
        seen.insert((x as i64 * 100, z as i64 * 100, x < 0.0, z < 0.0));
    }
    assert_eq!(seen.len(), 21 * 21, "every column is used");
}

#[test]
fn the_only_dry_block_in_the_sea_is_found() {
    let mut game = world();
    for x in -16..16 {
        for z in -16..16 {
            set_named(&mut game, (x, 62, z), "minecraft:water");
        }
    }
    for _ in 0..8 {
        let spot = game.arrival(GameMode::Survival);
        assert_eq!(spot, [0.5, 63.0, 0.5], "on the water at the spawn");
    }
    set_named(&mut game, (8, 62, 8), "minecraft:stone");
    for _ in 0..8 {
        assert_eq!(game.arrival(GameMode::Survival), [8.5, 63.0, 8.5]);
    }
    // Water over it, or a block that is not full, and it no longer counts.
    for cover in [
        "minecraft:water",
        "minecraft:oak_slab[type=bottom,waterlogged=false]",
        "minecraft:oak_slab[type=top,waterlogged=true]",
    ] {
        set_named(&mut game, (8, 63, 8), cover);
        assert_eq!(
            game.arrival(GameMode::Survival),
            [0.5, 63.0, 0.5],
            "{cover}"
        );
    }
    // A player falls through a torch.
    set_named(&mut game, (8, 63, 8), "minecraft:torch");
    assert_eq!(game.arrival(GameMode::Survival), [8.5, 63.0, 8.5]);
}

#[test]
fn adventure_players_appear_at_the_spawn_itself() {
    let mut game = world();
    fill_floor(&mut game, 69, -16..16, -16..16);
    for _ in 0..8 {
        assert_eq!(game.arrival(GameMode::Adventure), [0.5, 70.0, 0.5]);
    }
}

#[test]
fn the_chunks_of_the_square_stay_loaded() {
    let game = world();
    let mut chunks = game.spawn_chunks();
    chunks.sort_unstable();
    assert_eq!(chunks, CHUNKS);
}

/// Every block that was put on a lone stone in the sea of the official server,
/// and whether the next new player stood on it, stood in it, or was sent
/// elsewhere.
#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA"]
fn the_same_blocks_count_as_ground_as_on_the_official_server() {
    let root = std::env::var("RUSTMC_VANILLA_DATA").expect("RUSTMC_VANILLA_DATA");
    let tags = BlockTags::load(std::path::Path::new(&root)).expect("tags");
    let ground = [
        "stone",
        "oak_leaves[waterlogged=false]",
        "oak_slab[type=top,waterlogged=false]",
        "oak_stairs[half=top,waterlogged=false]",
        "oak_trapdoor[half=top,open=false,waterlogged=false]",
        "azalea",
        "magma_block",
        "ice",
        "packed_ice",
        "glass",
        "snow_block",
        "gravel",
        "barrier",
        "grass_block",
    ];
    let through = [
        "powder_snow",
        "oak_sign",
        "torch",
        "white_banner",
        "sweet_berry_bush",
        "oak_pressure_plate",
        "rail",
        "cobweb",
        "snow[layers=1]",
        "short_grass",
        "leaf_litter",
        "wildflowers",
    ];
    let refused = [
        "oak_leaves[waterlogged=true]",
        "oak_slab[type=top,waterlogged=true]",
        "oak_slab[type=bottom,waterlogged=false]",
        "oak_stairs[half=bottom,waterlogged=false]",
        "oak_fence[east=false,north=false,south=false,waterlogged=false,west=false]",
        "white_carpet",
        "moss_carpet",
        "soul_sand",
        "mud",
        "honey_block",
        "snow[layers=4]",
        "snow[layers=8]",
        "big_dripleaf[tilt=none]",
        "dirt_path",
        "farmland[moisture=0]",
        "farmland[moisture=7]",
    ];
    let mut wrong = Vec::new();
    for (names, expected) in [
        (&ground[..], (false, true)),
        (&through[..], (true, false)),
        (&refused[..], (false, false)),
    ] {
        for name in names {
            let state = format!("minecraft:{name}");
            let through = is_passable_block(&state);
            let found = (through, !through && is_ground(&state, &tags));
            if found != expected {
                wrong.push((name, found));
            }
        }
    }
    assert!(wrong.is_empty(), "(passes, ground) differ: {wrong:?}");
}
