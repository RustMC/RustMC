use super::*;

#[test]
fn classifies_chests_barrels_and_sounds() {
    assert!(is_chest_block("minecraft:chest"));
    assert!(is_chest_block("minecraft:trapped_chest"));
    assert!(is_chest_block("minecraft:copper_chest"));
    assert!(is_chest_block("minecraft:waxed_oxidized_copper_chest"));
    assert!(!is_chest_block("minecraft:ender_chest"));
    assert!(is_barrel_block("minecraft:barrel"));
    assert!(!is_container_block("minecraft:stone"));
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

#[test]
fn solid_blocks_block_chest_lid_while_air_glass_and_slabs_do_not() {
    assert!(blocks_chest_lid("minecraft:stone", Some(StateKind::Solid)));
    assert!(blocks_chest_lid(
        "minecraft:oak_planks",
        Some(StateKind::Solid)
    ));
    assert!(!blocks_chest_lid("minecraft:air", Some(StateKind::Air)));
    assert!(!blocks_chest_lid("minecraft:water", Some(StateKind::Fluid)));
    assert!(!blocks_chest_lid(
        "minecraft:oak_leaves",
        Some(StateKind::Leaves)
    ));
    assert!(!blocks_chest_lid("minecraft:glass", Some(StateKind::Solid)));
    assert!(!blocks_chest_lid(
        "minecraft:oak_slab[type=bottom]",
        Some(StateKind::Solid)
    ));
    assert!(!blocks_chest_lid(
        "minecraft:oak_slab[type=top]",
        Some(StateKind::Solid)
    ));
    assert!(blocks_chest_lid(
        "minecraft:oak_slab[type=double]",
        Some(StateKind::Solid)
    ));
    assert!(blocks_chest_lid(
        "minecraft:soul_sand",
        Some(StateKind::Solid)
    ));
    assert!(blocks_chest_lid("minecraft:mud", Some(StateKind::Solid)));
    assert!(!blocks_chest_lid(
        "minecraft:chest[facing=north,type=single]",
        Some(StateKind::Solid)
    ));
}

#[test]
fn open_screen_and_block_event_packets_match_measured_bytes() {
    let open = open_screen_packet(1, 2, "container.chest");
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
