//! The rule of `despawn` at its edges.
//!
//! Why: the distances are exact, and a wrong one would empty the night or fill
//! the world.
//! Done: the two distances, the wait and the kept monster.
//! Sources: docs/provenance/animals-and-monsters.md.

use super::super::MonsterKind;
use super::*;

fn zombie() -> Monster {
    Monster::new_for_test(MonsterKind::Zombie, 1, [0.0; 3])
}

#[test]
fn beyond_128_blocks_a_monster_goes_at_once() {
    assert!(!goes(&mut zombie(), 128.0 * 128.0, 1));
    assert!(goes(&mut zombie(), 128.05 * 128.05, 1));
}

#[test]
fn chance_takes_one_left_alone_for_600_ticks() {
    let mut mob = zombie();
    for _ in 0..600 {
        assert!(!goes(&mut mob, 40.0 * 40.0, 0));
    }
    assert!(!goes(&mut mob, 40.0 * 40.0, 1));
    assert!(goes(&mut mob, 40.0 * 40.0, 0));
    assert!(!goes(&mut mob, 31.0 * 31.0, 0), "a player came back");
    assert_eq!(mob.left_alone_ticks, 0);
}

#[test]
fn persistence_keeps_a_monster() {
    let mut mob = zombie();
    assert!(!stays_for_good(&mob));
    mob.other.insert(PERSISTENCE.to_owned(), Tag::Byte(1));
    assert!(stays_for_good(&mob));
}
