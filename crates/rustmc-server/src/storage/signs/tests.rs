//! Tests of the sign format.
//!
//! Why: a sign that loses a tag here loses it in the world for good.

use super::*;

fn text(value: &str) -> Tag {
    Tag::String(value.to_owned())
}

/// A sign as the official 26.3 server saved it, with formatted text.
fn official() -> Tag {
    let plain = |value| compound(&[("", text(value))]);
    let red = compound(&[("text", text("b")), ("color", text("red"))]);
    compound(&[
        ("id", text("minecraft:sign")),
        ("x", Tag::Int(45)),
        ("y", Tag::Int(-60)),
        ("z", Tag::Int(40)),
        ("keepPacked", Tag::Byte(0)),
        ("components", compound(&[])),
        ("is_waxed", Tag::Byte(1)),
        (
            "front_text",
            compound(&[
                ("has_glowing_text", Tag::Byte(1)),
                ("color", text("lime")),
                (
                    "messages",
                    Tag::List(vec![plain("a"), red, plain(""), plain("")]),
                ),
            ]),
        ),
        (
            "back_text",
            compound(&[
                ("has_glowing_text", Tag::Byte(0)),
                ("color", text("black")),
                ("messages", Tag::List(vec![text(""); 4])),
            ]),
        ),
    ])
}

#[test]
fn an_official_sign_is_written_back_unchanged() {
    let (pos, sign) = Sign::read(&official()).expect("a sign");
    assert_eq!(pos, (45, -60, 40));
    assert!(sign.waxed && sign.front.glowing && sign.front.has_text());
    assert_eq!(sign.front.color, "lime");
    assert!(!sign.back.has_text());
    assert_eq!(sign.tag(pos), official());
}

#[test]
fn a_new_sign_has_the_tags_of_an_official_one() {
    let Tag::Compound(expected) = official() else {
        unreachable!("a compound")
    };
    let sign = Sign::blank(SignKind::HangingSign);
    let Tag::Compound(tags) = sign.tag((1, 2, 3)) else {
        panic!("a compound")
    };
    assert!(tags.keys().eq(expected.keys()));
    assert_eq!(tags["back_text"], expected["back_text"]);
    assert_eq!(tags["front_text"], expected["back_text"]);
    assert_eq!(tags["id"], text("minecraft:hanging_sign"));
}

#[test]
fn clients_get_the_text_without_the_position() {
    let (_, sign) = Sign::read(&official()).expect("a sign");
    let Tag::Compound(tags) = sign.client_tag() else {
        panic!("a compound")
    };
    assert!(tags.keys().eq(["back_text", "front_text", "is_waxed"]));
}

#[test]
fn writing_replaces_filtered_text_and_keeps_the_other_side() {
    let side = compound(&[
        ("messages", Tag::List(vec![text("old"); 4])),
        ("filtered_messages", Tag::List(vec![text("***"); 4])),
        ("color", text("red")),
    ]);
    let mut side = SignSide::read(Some(&side));
    side.write([
        "new".to_owned(),
        String::new(),
        String::new(),
        String::new(),
    ]);
    let tag = side.tag();
    assert_eq!(tag.get("filtered_messages"), None);
    assert_eq!(
        tag.get("messages").and_then(Tag::as_list),
        Some([text("new"), text(""), text(""), text("")].as_slice())
    );
    assert_eq!(side.color, "red");
}

#[test]
fn damaged_text_is_read_as_a_blank_black_side() {
    let side = compound(&[
        ("messages", Tag::List(vec![text("too few")])),
        ("color", text("no color")),
    ]);
    assert_eq!(SignSide::read(Some(&side)).tag(), SignSide::default().tag());
    assert_eq!(SignSide::read(None), SignSide::default());
}

#[test]
fn saving_replaces_signs_and_leftovers_but_no_other_block_entity() {
    let entity = |id, x| {
        compound(&[
            ("id", text(id)),
            ("x", Tag::Int(x)),
            ("y", Tag::Int(5)),
            ("z", Tag::Int(0)),
        ])
    };
    let bell = entity("minecraft:bell", 1);
    let entities = vec![
        bell.clone(),
        entity("minecraft:sign", 2),
        entity("minecraft:bell", 3),
    ];
    let mut chunk = BTreeMap::from([("block_entities".to_owned(), Tag::List(entities))]);
    let sign = Sign::blank(SignKind::Sign);
    let signs = Signs::from([((3, 5, 0), sign.clone())]);
    merge_signs(&mut chunk, &signs);
    let expected = Tag::List(vec![bell, sign.tag((3, 5, 0))]);
    assert_eq!(chunk["block_entities"], expected);

    let mut empty = BTreeMap::new();
    merge_signs(&mut empty, &Signs::new());
    assert!(empty.is_empty(), "nothing to save adds no tag");
}

#[test]
fn only_dyes_have_a_color() {
    assert_eq!(dye_color("minecraft:light_blue_dye"), Some("light_blue"));
    for item in [
        "minecraft:dye",
        "minecraft:red_wool",
        "red_dye",
        "other:red_dye",
    ] {
        assert_eq!(dye_color(item), None, "{item}");
    }
}
