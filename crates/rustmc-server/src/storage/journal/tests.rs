//! Unit tests for `storage::journal`.
//!
//! Why: the journal is only needed after a crash, so its file is then often cut
//! off.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::storage::nbt::compound;

/// A directory of its own for one test, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("rustmc-journal-test-{}-{number}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }

    fn open(&self) -> (Journal, Vec<Edit>) {
        Journal::open(&self.0).expect("open")
    }

    fn file(&self) -> PathBuf {
        self.0.join("world.journal")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn block(x: i32, state: u32) -> Edit {
    Edit::Block(BlockEdit {
        x,
        y: -64,
        z: -x,
        state,
    })
}

fn chest(x: i32, slot: i32) -> Edit {
    Edit::Set {
        pos: (x, 64, 3),
        tag: compound(&[
            ("id", Tag::String("minecraft:chest".to_owned())),
            ("Slot", Tag::Int(slot)),
        ]),
    }
}

fn player(id: u8, health: f32) -> Edit {
    Edit::Player {
        uuid: [id; UUID_BYTES],
        tag: compound(&[("Health", Tag::Float(health))]),
    }
}

fn item(id: u8, saved_in: Option<(i32, i32)>, count: Option<i32>) -> Edit {
    Edit::Entity {
        uuid: [id; UUID_BYTES],
        chunk: (-3, 4),
        saved_in,
        tag: count.map(|count| compound(&[("Count", Tag::Int(count))])),
    }
}

fn write(journal: &mut Journal, edits: &[Edit]) {
    for edit in edits {
        journal.append(edit).expect("append");
    }
    journal.sync().expect("sync");
}

#[test]
fn every_kind_of_change_comes_back_in_order() {
    let dir = Dir::new();
    let (mut journal, replay) = dir.open();
    assert!(replay.is_empty() && journal.is_empty());
    let first = [
        block(1, 10),
        chest(2, 5),
        player(7, 20.0),
        item(7, None, Some(2)),
    ];
    let second = [block(-1, 0), Edit::Remove { pos: (2, 64, 3) }];
    write(&mut journal, &first);
    write(&mut journal, &second);
    drop(journal);
    let (journal, replay) = dir.open();
    assert_eq!(replay, [&first[..], &second].concat());
    assert_eq!(
        journal.len(),
        fs::metadata(dir.file()).expect("file").len(),
        "the length counts every byte"
    );
}

#[test]
fn a_tick_that_was_cut_off_anywhere_is_dropped_whole() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    write(&mut journal, &[block(1, 10)]);
    let whole = journal.len() as usize;
    write(&mut journal, &[block(2, 20), player(1, 3.0)]);
    drop(journal);
    let bytes = fs::read(dir.file()).expect("read");
    for end in whole..bytes.len() {
        fs::write(dir.file(), &bytes[..end]).expect("cut");
        let (mut journal, replay) = dir.open();
        assert_eq!(replay, [block(1, 10)], "cut at {end}");
        // What comes later stands behind the last whole tick.
        write(&mut journal, &[block(3, 30)]);
        assert_eq!(dir.open().1, [block(1, 10), block(3, 30)]);
    }
    let mut damaged = bytes;
    damaged[whole + 3] ^= 0xff;
    fs::write(dir.file(), &damaged).expect("damage");
    assert_eq!(dir.open().1, [block(1, 10)]);
}

#[test]
fn a_failed_write_refuses_changes_and_is_repeated_from_the_same_place() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    write(&mut journal, &[block(1, 10)]);
    // A file opened for reading refuses the write, as a full disk would.
    let read_only = File::open(dir.file()).expect("read only");
    let mut writable = std::mem::replace(&mut journal.file, read_only);
    journal.append(&block(2, 20)).expect("taken");
    assert!(journal.sync().is_err());
    assert!(journal.is_stalled());
    assert!(journal.append(&block(3, 30)).is_err(), "refused");
    // Half of the tick reached the file before the error.
    writable.seek(SeekFrom::End(0)).expect("seek");
    writable.write_all(&journal.tick[..9]).expect("half");
    journal.sync().expect("writable again");
    write(&mut journal, &[block(4, 40)]);
    drop(journal);
    assert_eq!(dir.open().1, [block(1, 10), block(2, 20), block(4, 40)]);
}

#[test]
fn a_record_that_is_too_large_is_refused_and_the_others_are_kept() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    journal.append(&block(1, 10)).expect("taken");
    let huge = Edit::Player {
        uuid: [1; UUID_BYTES],
        tag: compound(&[("Bytes", Tag::ByteArray(vec![0; MAX_CONTENT_BYTES]))]),
    };
    assert!(journal.append(&huge).is_err());
    write(&mut journal, &[block(2, 20)]);
    drop(journal);
    assert_eq!(dir.open().1, [block(1, 10), block(2, 20)]);
}

#[test]
fn compaction_keeps_the_newest_record_of_each_subject() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    write(&mut journal, &[block(1, 10), chest(2, 1), player(1, 9.0)]);
    write(
        &mut journal,
        &[
            item(1, None, Some(1)),
            item(2, None, Some(1)),
            item(1, Some((-4, 4)), None),
        ],
    );
    write(&mut journal, &[chest(2, 2), player(2, 8.0), block(1, 11)]);
    // A block and a container at the same place are different subjects.
    let gone = Edit::Remove { pos: (2, 64, 3) };
    let same_place = Edit::Block(BlockEdit {
        x: 2,
        y: 64,
        z: 3,
        state: 7,
    });
    write(&mut journal, &[gone.clone(), same_place.clone()]);
    let before = journal.len();
    journal.retain(|_| true).expect("compact");
    assert!(journal.len() < before);
    write(&mut journal, &[player(1, 1.0)]);
    drop(journal);
    let expected = [
        player(1, 9.0),
        item(2, None, Some(1)),
        item(1, Some((-4, 4)), None),
        player(2, 8.0),
        block(1, 11),
        gone,
        same_place.clone(),
        player(1, 1.0),
    ];
    let (mut journal, replay) = dir.open();
    assert_eq!(replay, expected);

    // After a save only what is chosen stays, or nothing.
    let chosen = Subject::Block((2, 64, 3));
    journal.retain(|subject| subject == chosen).expect("choose");
    assert_eq!(dir.open().1, [same_place]);
    journal.retain(|_| false).expect("empty");
    assert!(journal.is_empty());
    assert_eq!(fs::metadata(dir.file()).expect("file").len(), 0);
}

#[test]
fn starting_over_after_a_failed_write_includes_that_tick() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    write(&mut journal, &[block(1, 10)]);
    journal.file = File::open(dir.file()).expect("read only");
    journal.append(&block(2, 20)).expect("taken");
    assert!(journal.sync().is_err());
    journal.retain(|_| true).expect("start over");
    assert!(!journal.is_stalled());
    write(&mut journal, &[block(3, 30)]);
    drop(journal);
    assert_eq!(dir.open().1, [block(1, 10), block(2, 20), block(3, 30)]);
}

#[test]
fn an_unknown_record_stops_the_start_and_leaves_the_file() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    write(&mut journal, &[block(1, 10)]);
    drop(journal);
    let mut bytes = fs::read(dir.file()).expect("read");
    encode_record(99, (1, 2, 3), b"later", &mut bytes).expect("record");
    encode_record(KIND_COMMIT, (0, 0, 0), &[], &mut bytes).expect("commit");
    fs::write(dir.file(), &bytes).expect("write");
    let error = Journal::open(&dir.0).err().expect("refused");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(fs::read(dir.file()).expect("read"), bytes);
}

#[test]
fn the_journals_of_earlier_versions_are_taken_over_once() {
    let dir = Dir::new();
    fs::create_dir_all(&dir.0).expect("dir");
    // `journal.bin`: x, y, z, state and their CRC, the last record cut off.
    let mut blocks = Vec::new();
    for (x, state) in [(1i32, 10u32), (2, 20)] {
        let mut record = Vec::new();
        for value in [x, -64, -x] {
            record.extend(value.to_be_bytes());
        }
        record.extend(state.to_be_bytes());
        record.extend(crc32fast::hash(&record).to_be_bytes());
        blocks.extend(record);
    }
    fs::write(
        dir.0.join("journal.bin"),
        [&blocks[..], &[1, 2, 3]].concat(),
    )
    .expect("blocks");
    // `containers.journal`: today's records, the last tick without its end.
    let mut containers = Vec::new();
    chest(2, 1).encode(&mut containers).expect("chest");
    player(4, 5.0).encode(&mut containers).expect("player");
    encode_record(KIND_COMMIT, (0, 0, 0), &[], &mut containers).expect("commit");
    chest(9, 9).encode(&mut containers).expect("cut");
    fs::write(dir.0.join("containers.journal"), &containers).expect("containers");

    let expected = [block(1, 10), block(2, 20), chest(2, 1), player(4, 5.0)];
    assert_eq!(dir.open().1, expected);
    assert!(!dir.0.join("journal.bin").exists());
    assert!(!dir.0.join("containers.journal").exists());
    assert_eq!(dir.open().1, expected, "they are in the new file now");
}

#[test]
fn a_replaced_file_that_could_not_be_opened_is_opened_by_the_next_tick() {
    let dir = Dir::new();
    let (mut journal, _) = dir.open();
    write(&mut journal, &[block(1, 10)]);
    // As `retain` leaves it when the new file cannot be opened: the handle
    // is still that of the file it replaced.
    let old = open_for_writing(&dir.file()).expect("old");
    journal.retain(|_| true).expect("replaced");
    journal.file = old;
    journal.stalled = true;
    journal.sync().expect("nothing to write, but opened");
    write(&mut journal, &[block(2, 20)]);
    drop(journal);
    assert_eq!(dir.open().1, [block(1, 10), block(2, 20)]);
}
