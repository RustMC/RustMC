//! Unit tests for `storage::entities`.
//!
//! Why: these files hold entities RustMC does not know, which a save must not
//! lose.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("rustmc-entities-test-{}-{number}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CHUNK: (i32, i32) = (-1, 2);

fn sizes(item: &str) -> Option<u16> {
    (item == "minecraft:dirt").then_some(64)
}

fn is_readable(tag: &Tag, chunk: (i32, i32)) -> bool {
    GroundItem::read(tag, chunk, sizes).is_some()
}

/// The unmoving item of the official server from the module's sources.
fn official() -> Tag {
    compound(&[
        ("NoGravity", Tag::Byte(1)),
        ("Motion", Tag::List(vec![Tag::Double(0.0); 3])),
        ("Health", Tag::Short(5)),
        ("Invulnerable", Tag::Byte(0)),
        ("fall_distance", Tag::Double(0.0)),
        ("Air", Tag::Short(300)),
        ("OnGround", Tag::Byte(0)),
        ("PortalCooldown", Tag::Int(0)),
        ("Rotation", Tag::List(vec![Tag::Float(0.0); 2])),
        (
            "Item",
            compound(&[
                ("count", Tag::Int(7)),
                ("id", Tag::String("minecraft:dirt".to_owned())),
            ]),
        ),
        ("CustomName", Tag::String("Y".to_owned())),
        (
            "Pos",
            Tag::List(vec![
                Tag::Double(-5.5),
                Tag::Double(-58.0),
                Tag::Double(40.5),
            ]),
        ),
        ("PickupDelay", Tag::Short(i16::MAX)),
        ("Fire", Tag::Short(0)),
        ("id", Tag::String(ITEM.to_owned())),
        (
            "UUID",
            Tag::IntArray(vec![
                1_123_194_077,
                1_085_425_868,
                -1_359_755_200,
                -1_905_626_513,
            ]),
        ),
        ("Age", Tag::Short(i16::MIN)),
    ])
}

fn with(tag: &Tag, name: &str, value: Tag) -> Tag {
    let Tag::Compound(mut tags) = tag.clone() else {
        panic!("not a compound");
    };
    tags.insert(name.to_owned(), value);
    Tag::Compound(tags)
}

#[test]
fn an_official_item_is_read_and_written_back_the_same() {
    let item = GroundItem::read(&official(), CHUNK, sizes).expect("item");
    assert_eq!(item.stack.count(), 7);
    assert_eq!(item.position, [-5.5, -58.0, 40.5]);
    assert_eq!((item.age, item.pickup_delay), (i16::MIN, i16::MAX));
    assert_eq!(item.tag(), official());
}

#[test]
fn a_new_item_has_the_tags_of_the_official_server() {
    let stack = ItemStack::try_new("minecraft:dirt", 1, 64).expect("dirt");
    let item = GroundItem::new([7; 16], stack, [-5.5, 64.0, 40.5], [0.0, 0.2, 0.0], 10);
    let (Tag::Compound(new), Tag::Compound(official)) = (item.tag(), official()) else {
        panic!("not compounds");
    };
    let mut names: Vec<&str> = official.keys().map(String::as_str).collect();
    names.retain(|name| !matches!(*name, "NoGravity" | "CustomName"));
    assert_eq!(new.keys().collect::<Vec<_>>(), names);
    assert_eq!(GroundItem::read(&item.tag(), CHUNK, sizes), {
        let mut same = item.clone();
        let Tag::Compound(tags) = item.tag() else {
            panic!("not a compound");
        };
        same.other = tags;
        Some(same)
    });
}

#[test]
fn what_is_not_an_item_of_this_chunk_is_not_read() {
    let item = official();
    let unknown = compound(&[
        ("count", Tag::Int(1)),
        ("id", Tag::String("minecraft:unknown".to_owned())),
    ]);
    let far = Tag::List(vec![Tag::Double(1e300); 3]);
    for (name, value) in [
        ("id", Tag::String("minecraft:cow".to_owned())),
        ("Item", unknown),
        ("Pos", far),
        ("Motion", Tag::List(vec![Tag::Double(f64::NAN); 3])),
        ("UUID", Tag::IntArray(vec![1])),
        ("Age", Tag::Int(3)),
    ] {
        assert!(!is_readable(&with(&item, name, value), CHUNK), "{name}");
    }
    assert!(!is_readable(&item, (0, 2)), "another chunk");
}

#[test]
fn an_impossible_speed_is_not_kept() {
    let motion = [0.5, -1e300, 0.0].map(Tag::Double).to_vec();
    let item = with(&official(), "Motion", Tag::List(motion));
    let item = GroundItem::read(&item, CHUNK, sizes).expect("item");
    assert_eq!(item.velocity, [0.5, 0.0, 0.0]);
}

#[test]
fn a_save_replaces_items_and_keeps_every_other_entity() {
    let dir = Dir::new();
    let files = WorldFiles::new(&dir.0);
    let save = |items: Vec<Tag>| {
        let chunks = BTreeMap::from([(CHUNK, items)]);
        files.save_ground_items(chunks, is_readable, 1)
    };
    assert_eq!(files.load_entities(CHUNK).expect("load"), None);
    save(Vec::new()).expect("nothing to write");
    assert!(!files.entity_path(CHUNK).exists());

    let cow = with(&official(), "id", Tag::String("minecraft:cow".to_owned()));
    let from_a_mod = with(
        &official(),
        "Item",
        compound(&[("id", Tag::String("mod:gear".to_owned()))]),
    );
    save(vec![cow.clone(), from_a_mod.clone(), official()]).expect("save");
    let other = with(&official(), "Age", Tag::Short(12));
    save(vec![other.clone()]).expect("save");
    let expected = vec![cow.clone(), from_a_mod.clone(), other];
    assert_eq!(files.load_entities(CHUNK).expect("load"), Some(expected));
    save(Vec::new()).expect("save");
    let expected = vec![cow, from_a_mod];
    assert_eq!(files.load_entities(CHUNK).expect("load"), Some(expected));
    assert_eq!(files.load_entities((-2, 2)).expect("other chunk"), None);
}

#[test]
fn a_damaged_chunk_is_an_error_and_the_next_save_replaces_it() {
    let dir = Dir::new();
    let files = WorldFiles::new(&dir.0);
    let path = files.entity_path(CHUNK);
    let mut nbt = Vec::new();
    write_root(&compound(&[("Entities", Tag::Int(1))]), &mut nbt);
    let packed = compress(&nbt).expect("compress");
    save_chunks(&path, BTreeMap::from([(local(CHUNK), packed)]), 1).expect("write");
    assert!(matches!(
        files.load_entities(CHUNK),
        Err(StorageError::Malformed(..))
    ));
    let chunks = BTreeMap::from([(CHUNK, vec![official()])]);
    files
        .save_ground_items(chunks, is_readable, 1)
        .expect("save");
    let expected = Some(vec![official()]);
    assert_eq!(files.load_entities(CHUNK).expect("load"), expected);
}

#[test]
fn an_item_loses_whole_points_of_health() {
    let stack = ItemStack::try_new("minecraft:stone", 1, 64).expect("an item");
    let item = || GroundItem::new([1; 16], stack.clone(), [0.0; 3], [0.0; 3], 0);
    // Recorded on the official server: 3.7 damage leaves 1 of 5, and 5.6 nothing.
    let mut hurt = item();
    assert!(hurt.hurt(3.7));
    assert_eq!(hurt.tag().get("Health"), Some(&Tag::Short(1)));
    assert!(!hurt.hurt(1.0));
    assert!(!item().hurt(5.6));
}
