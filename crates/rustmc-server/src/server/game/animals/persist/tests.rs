//! Tests of keeping animals.
//!
//! Why: a tag that is read or written wrongly turns a lamb into a sheep or
//! loses a herd without a word.

use super::*;
use crate::server::game::falling::tests::test_game;

fn tags(pairs: &[(&str, Tag)]) -> BTreeMap<String, Tag> {
    let pairs = pairs.iter();
    pairs
        .map(|(name, tag)| ((*name).to_owned(), tag.clone()))
        .collect()
}

#[test]
fn an_animal_keeps_its_own_tags_and_those_rustmc_does_not_know() {
    let mut sheep = Animal::new_for_test(AnimalKind::Sheep, 5, [12.5, 64.0, -3.25], 0, 0, false);
    sheep.read_tags(tags(&[
        ("Age", Tag::Int(-1200)),
        ("Color", Tag::Byte(14)),
        ("Sheared", Tag::Byte(1)),
        ("CustomName", Tag::String("Dolly".to_owned())),
    ]));
    assert!(sheep.is_baby() && sheep.sheared);
    assert_eq!(sheep.wool_color, 14);
    sheep.sheared = false;
    let tag = sheep.tag().expect("alive");
    assert_eq!(tag.get("Age"), Some(&Tag::Int(-1200)));
    assert_eq!(tag.get("Sheared"), Some(&Tag::Byte(0)));
    assert_eq!(
        tag.get("CustomName"),
        Some(&Tag::String("Dolly".to_owned()))
    );

    // Above zero, the age is the time until it can breed again.
    sheep.read_tags(tags(&[("Age", Tag::Int(600))]));
    assert!(!sheep.is_baby());
    assert_eq!(sheep.breed_cooldown, 600);
    let tag = sheep.tag().expect("alive");
    assert_eq!(tag.get("Age"), Some(&Tag::Int(600)));

    sheep.health = 0.0;
    assert_eq!(sheep.tag(), None, "a dying animal is not kept");
}

#[test]
fn animals_of_an_earlier_version_move_into_the_entity_files() {
    let (mut game, dir) = test_game(&[(0, 0)]);
    game.source
        .files
        .save_entities(BTreeMap::new(), |_, _| false, 0)
        .expect("save");
    let old = game.source.files.folder().join(OLD_FILE);
    let done = game.source.files.folder().join(OLD_FILE_DONE);
    std::fs::create_dir_all(game.source.files.folder()).expect("folder");
    let uuid = "00000000-0000-0000-0000-00000000002a";
    let entry = serde_json::json!([{
        "kind": "minecraft:sheep", "uuid": uuid, "x": 20.5, "y": 70.0, "z": 4.5, "yaw": 90.0,
        "pitch": 0.0, "health": 6.0, "age": -100, "breed_cooldown": 0, "wool_color": 3,
        "sheared": true,
    }]);
    std::fs::write(&old, entry.to_string()).expect("write");
    let load = |game: &Game| game.source.files.load_entities((1, 0)).expect("load");

    game.adopt_old_animals();
    // Once more, as after a start that was cut short before the renaming.
    std::fs::rename(done, &old).expect("renamed");
    game.adopt_old_animals();

    assert!(!old.exists());
    let saved = load(&game).expect("a chunk with entities");
    assert_eq!(saved.len(), 1);
    let mob = SavedMob::read(&saved[0], (1, 0)).expect("a mob");
    assert_eq!((mob.id.as_str(), mob.health), ("minecraft:sheep", 6.0));
    assert_eq!(mob.placed.uuid[15], 42);
    assert_eq!(mob.other.get("Color"), Some(&Tag::Byte(3)));
    assert_eq!(mob.other.get("Age"), Some(&Tag::Int(-100)));
    std::fs::remove_dir_all(dir).expect("clean up");
}
