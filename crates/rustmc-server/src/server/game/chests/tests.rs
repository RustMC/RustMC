//! Unit tests for `server::game::chests`.
//!
//! Why: the two halves of a double chest must always find each other.

use super::*;
use crate::vanilla::feature::BlockTags;

#[test]
fn classifies_chests_barrels_and_sounds() {
    let tags = lid_tags();
    assert!(is_chest_block("minecraft:chest", &tags));
    assert!(is_chest_block("minecraft:trapped_chest", &tags));
    assert!(is_chest_block("minecraft:copper_chest", &tags));
    assert!(!is_chest_block("minecraft:ender_chest", &tags));
    assert!(is_barrel_block("minecraft:barrel"));
    assert!(!is_container_block("minecraft:stone", &tags));
    assert_eq!(
        container_sound("minecraft:chest", true),
        "minecraft:block.chest.open"
    );
    assert_eq!(
        container_sound("minecraft:trapped_chest", false),
        "minecraft:block.chest.close"
    );
    assert_eq!(
        container_sound("minecraft:barrel", true),
        "minecraft:block.barrel.open"
    );
    assert_eq!(
        container_sound("minecraft:weathered_copper_chest", false),
        "minecraft:block.copper_chest_weathered.close"
    );
    assert_eq!(
        container_sound("minecraft:waxed_oxidized_copper_chest", true),
        "minecraft:block.copper_chest_oxidized.open"
    );
}

#[test]
fn double_chest_partner_offsets_match_measured_26_3_directions() {
    assert_eq!(ccw_offset("north"), Some((-1, 0)));
    assert_eq!(ccw_offset("south"), Some((1, 0)));
    assert_eq!(ccw_offset("east"), Some((0, -1)));
    assert_eq!(ccw_offset("west"), Some((0, 1)));
    assert_eq!(cw_offset("north"), Some((1, 0)));
    assert_eq!(cw_offset("south"), Some((-1, 0)));
    assert_eq!(cw_offset("east"), Some((0, 1)));
    assert_eq!(cw_offset("west"), Some((0, -1)));
}

/// The tags the lid rule reads, as the official data has them for these blocks.
fn lid_tags() -> BlockTags {
    // Each call gets its own folder: tests run at the same time.
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rustmc-lid-tags-{}-{call}", std::process::id()));
    let tags = dir.join("data/minecraft/tags/block");
    std::fs::create_dir_all(&tags).expect("tags");
    for (name, values) in [
        (
            "causes_suffocation",
            r#"["minecraft:stone","minecraft:glass","minecraft:oak_leaves","minecraft:glowstone","minecraft:barrier","minecraft:oak_slab","minecraft:soul_sand"]"#,
        ),
        ("leaves", r#"["minecraft:oak_leaves"]"#),
        ("impermeable", r#"["minecraft:glass","minecraft:barrier"]"#),
        ("copper_chests", r#"["minecraft:copper_chest"]"#),
    ] {
        std::fs::write(
            tags.join(format!("{name}.json")),
            format!(r#"{{"values":{values}}}"#),
        )
        .expect("tag");
    }
    let loaded = BlockTags::load(&dir).expect("load");
    let _ = std::fs::remove_dir_all(&dir);
    loaded
}

#[test]
fn full_opaque_blocks_keep_a_chest_shut() {
    let tags = lid_tags();
    for (state, shut) in [
        ("minecraft:stone", true),
        ("minecraft:barrier", true),
        ("minecraft:oak_slab[type=double,waterlogged=false]", true),
        ("minecraft:mud", true),
        ("minecraft:soul_sand", true),
        ("minecraft:air", false),
        ("minecraft:glass", false),
        ("minecraft:oak_leaves", false),
        ("minecraft:glowstone", false),
        ("minecraft:oak_slab[type=bottom,waterlogged=false]", false),
        (
            "minecraft:chest[facing=north,type=single,waterlogged=false]",
            false,
        ),
    ] {
        assert_eq!(blocks_chest_lid(state, &tags), shut, "{state}");
    }
}

#[test]
fn open_screen_and_block_event_packets_match_measured_bytes() {
    let open = open_screen_packet(1, 2, "container.chest").expect("title");
    assert_eq!(open.id, clientbound::OPEN_SCREEN);
    let mut expected = vec![1, 2];
    expected.extend([0x0a, 0x08, 0x00, 0x09]);
    expected.extend(b"translate");
    expected.extend([0x00, 0x0f]);
    expected.extend(b"container.chest");
    expected.push(0x00);
    assert_eq!(open.body, expected);

    let ev = block_event_packet((2, -60, 2), 1, 1, 245);
    assert_eq!(ev.id, clientbound::BLOCK_EVENT);
    let mut exp_ev = pack_block_position(2, -60, 2).to_be_bytes().to_vec();
    exp_ev.extend([1, 1]);
    put_varint(245, &mut exp_ev);
    assert_eq!(ev.body, exp_ev);
}
