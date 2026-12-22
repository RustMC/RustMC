//! Tests of the sign rules against what the official 26.3 server did.
//!
//! Why: the text of a sign comes from a client and is shown to everyone.

use super::*;
use crate::java_wire::put_string;

#[test]
fn formatting_codes_are_taken_out() {
    // Each pair was written and read back on the official server.
    for (sent, kept) in [
        ("§cred§k", "red"),
        ("a\nb", "a\nb"),
        ("a\u{7f}b", "a\u{7f}b"),
        ("§", "§"),
        ("§§a", "§"),
        ("a§", "a§"),
        ("§zq", "§zq"),
        (" sp ", " sp "),
    ] {
        assert_eq!(plain(sent), kept, "{sent:?}");
    }
    assert_eq!(plain("§Lbold"), "bold", "capital letters are codes too");
}

#[test]
fn the_side_is_the_one_the_player_stands_at() {
    let pos = (3, -60, 3);
    let standing = "minecraft:oak_sign";
    let wall = "minecraft:oak_wall_sign";
    let hanging = "minecraft:oak_wall_hanging_sign";
    // Where the player stood on the official server, and whether the editor
    // opened for the front.
    for (base, props, x, z, front) in [
        (standing, "rotation=0", 3.5, 5.5, true),
        (standing, "rotation=0", 3.5, 1.5, false),
        (standing, "rotation=0", 5.5, 3.51, true),
        (standing, "rotation=0", 5.5, 3.49, false),
        (standing, "rotation=2", 5.5, 5.55, true),
        (standing, "rotation=2", 5.5, 5.45, false),
        (standing, "rotation=2", 1.5, 1.55, true),
        (standing, "rotation=2", 1.5, 1.45, false),
        (wall, "facing=north", 5.5, 3.93, true),
        (wall, "facing=north", 5.5, 3.945, false),
        ("minecraft:oak_hanging_sign", "rotation=0", 5.5, 3.55, true),
        ("minecraft:oak_hanging_sign", "rotation=0", 5.5, 3.45, false),
        (hanging, "facing=north", 5.5, 3.55, false),
        (hanging, "facing=north", 5.5, 3.45, true),
    ] {
        let seen = stands_in_front(base, props, pos, [x, -60.0, z]);
        assert_eq!(seen, front, "{base}[{props}] from {x} {z}");
    }
}

#[test]
fn a_hanging_sign_goes_next_to_another_except_on_its_faces() {
    let on_wall = "facing=north,waterlogged=false";
    let takes = |props| {
        (0..6)
            .filter(|face| takes_hanging_sign(props, *face))
            .collect()
    };
    let faces: Vec<u32> = takes(on_wall);
    assert_eq!(faces, [0, 1, 4, 5]);
    let faces: Vec<u32> = takes("attached=false,rotation=0");
    assert_eq!(faces, [0], "below one that hangs from the ceiling");
}

fn update(lines: &[&str], side: &[u8]) -> Vec<u8> {
    let mut body = pack_block_position(-5, 70, 9).to_be_bytes().to_vec();
    for line in lines {
        put_string(line, &mut body);
    }
    body.extend(side);
    body
}

#[test]
fn updates_are_read_as_the_official_server_reads_them() {
    let read = SignUpdate::decode(&update(&["a", "§lb", "", "d"], &[0])).expect("valid");
    assert_eq!(read.pos, (-5, 70, 9));
    assert_eq!(read.lines, ["a", "b", "", "d"]);
    assert!(!read.front);
    // 384 characters are allowed, however many bytes they take.
    let long = "€".repeat(MAX_LINE_UNITS);
    assert!(SignUpdate::decode(&update(&[&long, "", "", ""], &[1])).is_some());
    let too_long = "y".repeat(MAX_LINE_UNITS + 1);
    let whole = update(&["", "", "", ""], &[1]);
    for wrong in [
        update(&[&too_long, "", "", ""], &[1]),
        update(&["", "", ""], &[1]),
        update(&["", "", "", ""], &[2]),
        update(&["", "", "", ""], &[1, 0]),
        whole[..whole.len() - 1].to_vec(),
        whole[..4].to_vec(),
    ] {
        assert!(SignUpdate::decode(&wrong).is_none(), "{wrong:?}");
    }
}
