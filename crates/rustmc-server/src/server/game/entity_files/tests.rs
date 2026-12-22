//! Tests of saving items, animals and monsters.
//!
//! Why: an entity is only in the journal until its chunk is written, so the
//! journal must not let go of it before that; and one that crosses into another
//! chunk must be in one file, not in two or none.

use super::*;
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

fn cow(x: f64) -> SavedMob {
    SavedMob::new("minecraft:cow", [7; 16], [x, 70.0, 8.5], 0.0, 10.0)
}

fn saved(game: &Game, chunk: ChunkPos) -> Vec<Tag> {
    let entities = game.source.files.load_entities(chunk).expect("load");
    entities.unwrap_or_default()
}

#[test]
fn an_animal_is_in_the_file_of_the_chunk_it_walked_into() {
    let (mut game, dir) = test_game(&[(0, 0), (1, 0)]);
    game.animal_types.cow = Some(1);
    // One that RustMC does not move stays as it is through every save.
    let mut still = cow(4.5);
    still.placed.uuid = [8; 16];
    still.other.insert("NoAI".to_owned(), Tag::Byte(1));
    let files = game.source.files.clone();
    let chunks = BTreeMap::from([((0, 0), vec![still.tag(), cow(15.5).tag()])]);
    files.save_entities(chunks, |_, _| false, 0).expect("save");
    game.add_saved_entities((0, 0), &saved(&game, (0, 0)));
    let id = *game.animals.keys().next().expect("a cow");
    assert_eq!(game.animals.len(), 1);

    let animal = game.animals.get_mut(&id).expect("a cow");
    animal.position[0] = 16.5;
    game.entity_work.note_crossing(id, (0, 0), (1, 0));
    let edits = game.take_entity_edits();
    let [
        Edit::Entity {
            chunk,
            saved_in,
            tag,
            ..
        },
    ] = edits.as_slice()
    else {
        panic!("one record, not {edits:?}");
    };
    assert_eq!((*chunk, *saved_in), ((1, 0), Some((0, 0))));

    // After a crash the record brings it back once, in the right file.
    game.animals.clear();
    game.replay_entity(&[7; 16], *chunk, *saved_in, tag.as_ref());
    assert!(game.save_entity_files(0));
    assert_eq!(saved(&game, (0, 0)), [still.tag()]);
    assert_eq!(saved(&game, (1, 0)).len(), 1);

    // And one that is gone is in no file.
    let mut animal = game.animals.drain().next().expect("a cow").1;
    game.entity_work.note_gone(id, &mut animal);
    assert!(game.save_entity_files(0));
    assert_eq!(saved(&game, (1, 0)), []);
    std::fs::remove_dir_all(dir).expect("clean up");
}
