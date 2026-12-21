//! Unit tests for the block-play geometry rules.
//!
//! Why: a block placed inside a player would trap them.

use super::*;

#[test]
fn neighbours_follow_the_protocol_face_order() {
    let pos = (10, 64, -3);
    assert_eq!(neighbour(pos, 0), Some((10, 63, -3)));
    assert_eq!(neighbour(pos, 1), Some((10, 65, -3)));
    assert_eq!(neighbour(pos, 2), Some((10, 64, -4)));
    assert_eq!(neighbour(pos, 3), Some((10, 64, -2)));
    assert_eq!(neighbour(pos, 4), Some((9, 64, -3)));
    assert_eq!(neighbour(pos, 5), Some((11, 64, -3)));
    assert_eq!(neighbour(pos, 6), None);
}

#[test]
fn a_player_occupies_the_two_cells_of_their_hitbox_only() {
    let feet = [0.5, 64.0, 0.5];
    assert!(overlaps(feet, (0, 64, 0)));
    assert!(overlaps(feet, (0, 65, 0)));
    assert!(!overlaps(feet, (0, 66, 0)));
    assert!(!overlaps(feet, (0, 63, 0)));
    assert!(!overlaps(feet, (1, 64, 0)));
    // Standing on a cell edge touches both neighbours.
    assert!(overlaps([1.0, 64.0, 0.5], (1, 64, 0)));
}
