//! Unit tests for `storage::items`. The tags are those the official 26.3
//! server wrote for the same items.
//!
//! Why: an item saved incompletely loses its name or enchantments for good.

use super::*;

fn sizes(item: &str) -> Option<u16> {
    match item {
        "minecraft:stone" => Some(64),
        "minecraft:diamond_sword" | "minecraft:potion" | "minecraft:enchanted_book" => Some(1),
        "minecraft:suspicious_stew" | "minecraft:goat_horn" | "minecraft:iron_chestplate" => {
            Some(1)
        }
        "minecraft:ominous_bottle" => Some(64),
        _ => None,
    }
}

fn stack(id: &str, count: i32, components: &[(&str, Tag)]) -> Tag {
    let mut pairs = vec![("id", string(id)), ("count", Tag::Int(count))];
    if !components.is_empty() {
        pairs.push(("components", compound(components)));
    }
    compound(&pairs)
}

#[test]
fn stacks_keep_every_component_the_official_server_wrote() {
    let sword = stack(
        "minecraft:diamond_sword",
        1,
        &[
            (
                ENCHANTMENTS,
                compound(&[
                    ("minecraft:sharpness", Tag::Int(3)),
                    ("minecraft:unbreaking", Tag::Int(1)),
                ]),
            ),
            (DAMAGE, Tag::Int(5)),
            (CUSTOM_NAME, string("Blade")),
            (REPAIR_COST, Tag::Int(3)),
        ],
    );
    let read = read_stack(&sword, sizes).expect("sword");
    assert_eq!(read.components().damage(), Some(5));
    assert_eq!(read.components().custom_name(), Some("Blade"));
    assert_eq!(
        read.components().enchantments().get("minecraft:sharpness"),
        Some(&3)
    );
    assert_eq!(stack_tag(&read), sword);

    let others = [
        stack("minecraft:stone", 64, &[]),
        stack(
            "minecraft:potion",
            1,
            &[(
                POTION_CONTENTS,
                compound(&[("potion", string("minecraft:swiftness"))]),
            )],
        ),
        stack(
            "minecraft:enchanted_book",
            1,
            &[(
                STORED_ENCHANTMENTS,
                compound(&[("minecraft:mending", Tag::Int(1))]),
            )],
        ),
        stack(
            "minecraft:suspicious_stew",
            1,
            &[(
                STEW_EFFECTS,
                Tag::List(vec![compound(&[
                    ("id", string("minecraft:speed")),
                    ("duration", Tag::Int(120)),
                ])]),
            )],
        ),
        stack(
            "minecraft:goat_horn",
            1,
            &[(INSTRUMENT, string("minecraft:seek_goat_horn"))],
        ),
        stack(
            "minecraft:iron_chestplate",
            1,
            &[(
                TRIM,
                compound(&[
                    ("pattern", string("minecraft:coast")),
                    ("material", string("minecraft:gold")),
                ]),
            )],
        ),
        stack(
            "minecraft:ominous_bottle",
            2,
            &[(OMINOUS_AMPLIFIER, Tag::Int(2))],
        ),
        stack(
            "minecraft:stone",
            1,
            &[(ITEM_NAME, compound(&[("translate", string("block.x"))]))],
        ),
    ];
    for tag in others {
        let read = read_stack(&tag, sizes).expect("readable");
        assert_eq!(stack_tag(&read), tag);
    }
}

#[test]
fn what_cannot_be_kept_exactly_is_not_read() {
    let unread = [
        stack("minecraft:no_such_item", 1, &[]),
        stack("minecraft:stone", 0, &[]),
        stack("minecraft:stone", 65, &[]),
        stack(
            "minecraft:stone",
            1,
            &[("minecraft:lore", Tag::List(vec![]))],
        ),
        stack("minecraft:stone", 1, &[(DAMAGE, Tag::Int(-1))]),
        stack(
            "minecraft:potion",
            1,
            &[(
                POTION_CONTENTS,
                compound(&[
                    ("potion", string("minecraft:swiftness")),
                    ("custom_color", Tag::Int(255)),
                ]),
            )],
        ),
        stack(
            "minecraft:stone",
            1,
            &[(
                CUSTOM_NAME,
                compound(&[("text", string("a")), ("color", string("red"))]),
            )],
        ),
        compound(&[("count", Tag::Int(1))]),
    ];
    for tag in unread {
        assert_eq!(read_stack(&tag, sizes), Err(Unread), "{tag:?}");
    }
}
