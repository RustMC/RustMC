//! Unit tests for `storage::players`.
//!
//! Why: a player brought from the official server should lose nothing.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::item::ItemStack;
use crate::storage::nbt::compound;

struct TempWorld(PathBuf);

impl TempWorld {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!(
            "rustmc-players-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        )))
    }

    fn files(&self) -> WorldFiles {
        WorldFiles::new(&self.0)
    }
}

impl Drop for TempWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const UUID: [u8; 16] = [0xab; 16];

fn sizes(item: &str) -> Option<u16> {
    match item {
        "minecraft:stone" | "minecraft:torch" => Some(64),
        "minecraft:iron_helmet" | "minecraft:shield" => Some(1),
        _ => None,
    }
}

fn item(id: &str, count: i32) -> Vec<(&str, Tag)> {
    vec![
        ("id", Tag::String(id.to_owned())),
        ("count", Tag::Int(count)),
    ]
}

fn in_slot(slot: i8, id: &str, count: i32) -> Tag {
    let mut pairs = item(id, count);
    pairs.push(("Slot", Tag::Byte(slot)));
    compound(&pairs)
}

fn required() -> Vec<(&'static str, Tag)> {
    vec![
        (
            "Pos",
            Tag::List(vec![Tag::Double(1.5), Tag::Double(70.0), Tag::Double(-3.0)]),
        ),
        (
            "Rotation",
            Tag::List(vec![Tag::Float(90.0), Tag::Float(-10.0)]),
        ),
        ("playerGameType", Tag::Int(0)),
    ]
}

fn write(files: &WorldFiles, pairs: &[(&str, Tag)]) {
    write_gzip_nbt(&files.player_path(&UUID), &compound(pairs)).expect("write");
}

#[test]
fn a_player_comes_back_as_they_left() {
    let world = TempWorld::new();
    let files = world.files();
    assert_eq!(files.load_player(&UUID, sizes).expect("load"), None);
    let mut player = PlayerData::new([10.5, 70.0, -3.25], GameMode::Survival);
    player.yaw = 90.0;
    player.health = 13.5;
    player.food = 17;
    player.saturation = 2.5;
    player.fall_distance = 4.0;
    let stone = ItemStack::try_new("minecraft:stone", 40, 64).expect("stone");
    let shield = ItemStack::try_new("minecraft:shield", 1, 1).expect("shield");
    player.inventory.set_held_slot(4).expect("held");
    player
        .inventory
        .set_slot(4, Some(stone.clone()))
        .expect("slot");
    player.inventory.set_slot(35, Some(stone)).expect("slot");
    player
        .inventory
        .set_slot(OFF_HAND_SLOT, Some(shield))
        .expect("slot");
    player.air = -7;
    player.fire = 140;
    player.frozen = 75;
    files.save_player(&UUID, &player).expect("save");
    let back = files
        .load_player(&UUID, sizes)
        .expect("load")
        .expect("saved");
    assert_eq!(back.inventory.held_slot(), 4);
    assert!(back.inventory.all_slots().eq(player.inventory.all_slots()));
    player.inventory = back.inventory.clone();
    player.other = back.other.clone();
    assert_eq!(back, player);

    // Thawed: the tag goes away, as in the official server's files.
    assert_eq!(back.other.get("TicksFrozen"), Some(&Tag::Int(75)));
    player.frozen = 0;
    files.save_player(&UUID, &player).expect("save");
    let warm = files
        .load_player(&UUID, sizes)
        .expect("load")
        .expect("saved");
    assert_eq!((warm.frozen, warm.other.get("TicksFrozen")), (0, None));
}

#[test]
fn a_player_of_the_official_server_keeps_everything() {
    let world = TempWorld::new();
    let files = world.files();
    let filled_map = {
        let mut pairs = item("minecraft:filled_map", 1);
        pairs.push(("components", compound(&[("minecraft:map_id", Tag::Int(3))])));
        pairs
    };
    let mut pairs = required();
    let mut map_in_slot = filled_map.clone();
    map_in_slot.push(("Slot", Tag::Byte(2)));
    pairs.extend([
        ("Health", Tag::Float(17.0)),
        ("foodLevel", Tag::Int(19)),
        ("XpLevel", Tag::Int(30)),
        ("SelectedItemSlot", Tag::Int(8)),
        (
            "abilities",
            compound(&[("flying", Tag::Byte(0)), ("mayBuild", Tag::Byte(1))]),
        ),
        (
            "Inventory",
            Tag::List(vec![
                in_slot(0, "minecraft:stone", 64),
                compound(&map_in_slot),
                in_slot(8, "minecraft:torch", 12),
            ]),
        ),
        (
            "equipment",
            compound(&[
                ("head", compound(&item("minecraft:iron_helmet", 1))),
                ("offhand", compound(&item("minecraft:shield", 1))),
                ("saddle", compound(&item("minecraft:saddle", 1))),
            ]),
        ),
    ]);
    write(&files, &pairs);
    let player = files
        .load_player(&UUID, sizes)
        .expect("load")
        .expect("saved");
    assert_eq!((player.health, player.food), (17.0, 19));
    let held = player.inventory.held_item().expect("torches");
    assert_eq!((held.item(), held.count()), ("minecraft:torch", 12));
    let worn = |slot| player.inventory.get_slot(slot).map(ItemStack::item);
    assert_eq!(worn(HEAD_SLOT), Some("minecraft:iron_helmet"));
    assert_eq!(worn(OFF_HAND_SLOT), Some("minecraft:shield"));
    assert_eq!(player.inventory.get_slot(2), None);
    assert_eq!(player.kept.len(), 1, "the map is not modelled");

    files.save_player(&UUID, &player).expect("save");
    let saved = read_gzip_nbt(&files.player_path(&UUID))
        .expect("read")
        .expect("file");
    for (name, tag) in &pairs {
        assert_eq!(saved.get(name), Some(tag), "{name}");
    }
}

#[test]
fn a_kept_stack_moves_when_its_slot_was_used() {
    let world = TempWorld::new();
    let files = world.files();
    let mut pairs = required();
    pairs.push((
        "Inventory",
        Tag::List(vec![in_slot(0, "minecraft:unknown", 3)]),
    ));
    write(&files, &pairs);
    let mut player = files
        .load_player(&UUID, sizes)
        .expect("load")
        .expect("saved");
    let stone = ItemStack::try_new("minecraft:stone", 1, 64).expect("stone");
    player.inventory.grant_item(stone).expect("first slot");
    files.save_player(&UUID, &player).expect("save");
    let saved = read_gzip_nbt(&files.player_path(&UUID))
        .expect("read")
        .expect("file");
    assert_eq!(
        saved.get("Inventory"),
        Some(&Tag::List(vec![
            in_slot(0, "minecraft:stone", 1),
            in_slot(1, "minecraft:unknown", 3),
        ]))
    );
}

#[test]
fn older_files_read_as_a_fresh_player_and_damaged_ones_are_errors() {
    let world = TempWorld::new();
    let files = world.files();
    write(&files, &required());
    let player = files
        .load_player(&UUID, sizes)
        .expect("load")
        .expect("saved");
    assert_eq!(player.health, FULL_HEALTH);
    assert_eq!(player.food, FULL_FOOD);
    assert_eq!(player.position, [1.5, 70.0, -3.0]);

    let damaged = [
        ("Health", Tag::Float(f32::NAN)),
        ("foodLevel", Tag::Int(-1)),
        ("SelectedItemSlot", Tag::Int(9)),
        (
            "Inventory",
            Tag::List(vec![in_slot(36, "minecraft:stone", 1)]),
        ),
        ("Inventory", Tag::Int(0)),
        ("fall_distance", Tag::Double(f64::INFINITY)),
        (
            "Pos",
            Tag::List(vec![Tag::Double(MAX_SAVED_COORDINATE * 2.0); 3]),
        ),
        ("Pos", Tag::List(vec![Tag::Double(0.0); 2])),
        ("playerGameType", Tag::Int(7)),
    ];
    for (name, tag) in damaged {
        let mut pairs = required();
        pairs.retain(|(other, _)| *other != name);
        pairs.push((name, tag));
        write(&files, &pairs);
        assert!(
            matches!(
                files.load_player(&UUID, sizes),
                Err(StorageError::Malformed(_, what)) if what == name
            ),
            "{name}"
        );
    }
    std::fs::write(files.player_path(&UUID), b"not gzip").expect("write");
    assert!(files.load_player(&UUID, sizes).is_err());
}

/// A player file of the official server, named by `RUSTMC_VANILLA_PLAYER`,
/// must come out of a load and a save with the same contents.
#[test]
#[ignore = "needs RUSTMC_VANILLA_PLAYER and RUSTMC_ITEM_REPORTS"]
fn an_official_player_file_survives_a_load_and_a_save() {
    let source = std::env::var_os("RUSTMC_VANILLA_PLAYER").expect("player file");
    let reports = std::env::var_os("RUSTMC_ITEM_REPORTS").expect("item reports");
    let table =
        crate::server::items::ItemTable::load(std::path::Path::new(&reports)).expect("items");
    let world = TempWorld::new();
    let files = world.files();
    let path = files.player_path(&UUID);
    std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
    std::fs::copy(&source, &path).expect("copy");
    let before = read_gzip_nbt(&path).expect("read").expect("file");
    let player = files
        .load_player(&UUID, |item| table.max_stack(item))
        .expect("load")
        .expect("saved");
    assert!(player.kept.is_empty(), "unread: {:?}", player.kept);
    files.save_player(&UUID, &player).expect("save");
    assert_eq!(read_gzip_nbt(&path).expect("read"), Some(before));
}

#[test]
fn a_damaged_player_file_is_replaced_at_the_next_save() {
    let world = TempWorld::new();
    let files = world.files();
    let path = files.player_path(&UUID);
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(&path, b"not a gzip file").expect("damage");
    assert!(files.load_player(&UUID, sizes).is_err());
    let player = PlayerData::new([1.5, 64.0, 2.5], GameMode::Survival);
    files.save_player(&UUID, &player).expect("save");
    let back = files
        .load_player(&UUID, sizes)
        .expect("load")
        .expect("saved");
    assert_eq!(back.position, player.position);
}

#[test]
fn an_unreadable_stack_waits_when_the_inventory_is_full() {
    let world = TempWorld::new();
    let files = world.files();
    let mut pairs = required();
    let unknown = in_slot(3, "minecraft:unknown", 5);
    let torn_shield = compound(&item("minecraft:unknown_shield", 1));
    pairs.push(("Inventory", Tag::List(vec![unknown.clone()])));
    pairs.push(("equipment", compound(&[("offhand", torn_shield)])));
    write(&files, &pairs);
    let load = || {
        let loaded = files.load_player(&UUID, sizes).expect("load");
        loaded.expect("saved")
    };
    let mut player = load();
    let stone = ItemStack::try_new("minecraft:stone", 64, 64).expect("stone");
    for slot in ALL_SLOTS {
        let fits = slot <= *TOTAL_SLOTS.end() || slot == OFF_HAND_SLOT;
        let stack = fits.then(|| stone.clone());
        player.inventory.set_slot(slot, stack).expect("slot");
    }
    // Twice, so that waiting stacks are read and written back too.
    for _ in 0..2 {
        files.save_player(&UUID, &player).expect("save");
        player = load();
        assert_eq!(player.kept.len(), 2);
    }
    player.inventory.set_slot(3, None).expect("slot");
    player.inventory.set_slot(20, None).expect("slot");
    files.save_player(&UUID, &player).expect("save");
    let saved = read_gzip_nbt(&files.player_path(&UUID))
        .expect("read")
        .expect("file");
    let inventory = saved.get("Inventory").and_then(Tag::as_list).expect("list");
    assert!(inventory.contains(&unknown));
    assert!(inventory.contains(&in_slot(20, "minecraft:unknown_shield", 1)));
    assert_eq!(saved.get(WITHOUT_ROOM), None);
}
