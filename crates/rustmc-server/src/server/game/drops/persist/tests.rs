//! Tests of saving items on the ground.
//!
//! Why: an item is only in the journal until its chunk is written, so the
//! journal must not let go of it before that.

use crate::item::ItemStack;
use crate::server::game::falling::tests::test_game;
use crate::storage::journal::{Edit, Journal};

#[test]
fn an_item_in_a_chunk_that_is_still_loading_stays_in_the_journal() {
    let (mut game, dir) = test_game(&[(0, 0)]);
    let stack = || ItemStack::try_new("minecraft:stone", 3, 64).expect("stone");
    game.add_item(stack(), [8.5, 70.0, 8.5], [0.0; 3], 0);
    game.add_item(stack(), [88.5, 70.0, 8.5], [0.0; 3], 0);
    game.save_all();
    let directory = game.source.files.journal_directory();
    let written = game.source.files.load_entities((0, 0)).expect("load");
    assert_eq!(written.map(|entities| entities.len()), Some(1));
    drop(game);

    let (_, edits) = Journal::open(&directory).expect("journal");
    let chunks: Vec<_> = edits.iter().flat_map(Edit::chunks).collect();
    assert_eq!(chunks, [(5, 0)]);
    std::fs::remove_dir_all(dir).expect("clean up");
}
