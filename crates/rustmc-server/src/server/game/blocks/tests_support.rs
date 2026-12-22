//! Tests for blocks that come down when what holds them is gone.
//!
//! Why: every change to the world goes through here, so a chain has to end
//! and nothing that still stands may be touched.

use crate::server::game::falling::tests::test_game;

#[test]
fn a_whole_chain_comes_down_and_the_rest_stays() {
    let (mut game, dir) = test_game(&[(0, 0)]);
    let id = |game: &super::Game, key: &str| game.source.tables.state(key).expect("state").id;
    let stone = id(&game, "minecraft:stone");
    let carpet = id(&game, "minecraft:white_carpet");
    let torch = id(&game, "minecraft:torch");
    let air = game.source.tables.air_state();

    for x in [3, 5] {
        assert!(game.set_block((x, 100, 3), stone));
    }
    // Carpets lie on carpets, so the lowest one holds them all.
    for y in 101..106 {
        assert!(game.set_block((3, y, 3), carpet));
    }
    assert!(game.set_block((5, 101, 3), torch));

    assert!(game.set_block((3, 100, 3), air));
    for y in 100..106 {
        assert_eq!(game.store.block(3, y, 3), Some(air), "height {y}");
    }
    assert_eq!(game.store.block(5, 101, 3), Some(torch));

    // Another block in its place holds it just as well.
    let dirt = id(&game, "minecraft:dirt");
    assert!(game.set_block((5, 100, 3), dirt));
    assert_eq!(game.store.block(5, 101, 3), Some(torch));
    assert!(game.set_block((5, 100, 3), air));
    assert_eq!(game.store.block(5, 101, 3), Some(air));

    drop(game);
    let _ = std::fs::remove_dir_all(dir);
}

/// Players decide how long a chain is, so its length must not use up the
/// stack: each banner here hangs on the one before it.
#[test]
fn a_chain_of_thousands_comes_down_without_running_out_of_stack() {
    const LENGTH: i32 = 6400;
    let chunks: Vec<_> = (0..=LENGTH / 16).map(|cx| (cx, 0)).collect();
    let (mut game, dir) = test_game(&chunks);
    let id = |game: &super::Game, key: &str| game.source.tables.state(key).expect("state").id;
    let stone = id(&game, "minecraft:stone");
    let banner = id(&game, "minecraft:white_wall_banner[facing=east]");
    let air = game.source.tables.air_state();

    assert!(game.set_block((0, 100, 3), stone));
    for x in 1..LENGTH {
        assert!(game.set_block((x, 100, 3), banner));
    }
    assert!(game.set_block((0, 100, 3), air));
    for x in 0..LENGTH {
        assert_eq!(game.store.block(x, 100, 3), Some(air), "banner {x}");
    }

    drop(game);
    let _ = std::fs::remove_dir_all(dir);
}
