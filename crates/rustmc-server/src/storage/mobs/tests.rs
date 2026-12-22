//! Tests of reading and writing mobs.
//!
//! Why: what cannot be read must be left in its file, or it is lost.

use super::*;
use crate::storage::nbt::compound;

fn cow() -> SavedMob {
    SavedMob::new("minecraft:cow", [7; 16], [8.5, 70.0, -8.5], 90.0, 10.0)
}

#[test]
fn a_mob_is_read_as_it_was_written() {
    let mut cow = cow();
    cow.placed.velocity = [0.0, -0.0784, 0.0];
    cow.placed.on_ground = true;
    let tag = cow.tag();
    let read = SavedMob::read(&tag, (0, -1)).expect("a mob");
    assert_eq!(read.placed, cow.placed);
    assert_eq!((read.yaw, read.health), (90.0, 10.0));
    assert_eq!(read.tag(), tag);
    assert_eq!(SavedMob::read(&tag, (0, 0)), None, "it is in another chunk");
}

#[test]
fn mobs_rustmc_cannot_show_or_move_are_not_read() {
    let with = |name: &str, value: Tag| {
        let mut cow = cow();
        cow.other.insert(name.to_owned(), value);
        SavedMob::read(&cow.tag(), (0, -1))
    };
    assert!(with("NoAI", Tag::Byte(0)).is_some());
    assert_eq!(with("NoAI", Tag::Byte(1)), None);
    assert_eq!(with("IsBaby", Tag::Byte(1)), None);
    let rider = compound(&[("id", Tag::String("minecraft:skeleton".to_owned()))]);
    assert_eq!(with("Passengers", Tag::List(vec![rider])), None);
    let mut dead = cow();
    dead.health = 0.0;
    assert_eq!(SavedMob::read(&dead.tag(), (0, -1)), None);
}
