//! Crash-safe journal of container contents and of the players who changed
//! them.
//!
//! Why: chunk and player files are rewritten only at autosave and shutdown.
//! This journal makes chest, barrel and furnace contents durable each tick,
//! together with the inventory of every player who moved items that tick, so
//! that after a crash both match and nothing is duplicated or lost.
//! Done: length-prefixed NBT records with a CRC-32 per record; each tick's
//! records end with a commit record and are synced together, so startup
//! replays only whole ticks and drops anything after the last commit; reset
//! after a complete save.
//! Not done: compaction between autosaves.
//!
//! Sources: RustMC internal design modeled on `storage/journal.rs`.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use super::nbt::{Tag, parse_root, write_root};
use super::region_file::{create_dir_durably, replace_atomically};

/// Maximum encoded payload length for a single record: a whole player file,
/// whose items may carry large components, must fit.
const MAX_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;
const KIND_SET: u8 = 1;
const KIND_REMOVE: u8 = 2;
const KIND_PLAYER: u8 = 3;
/// Ends the records of one tick; records after the last one are dropped.
const KIND_COMMIT: u8 = 4;
const UUID_BYTES: usize = 16;
/// Fixed record header: kind (1) + x/y/z (12) + payload_len (4).
const HEADER_BYTES: usize = 17;
const CRC_BYTES: usize = 4;

/// One durable change to a container block entity.
#[derive(Debug, Clone, PartialEq)]
pub enum ContainerEdit {
    /// Replace or create the container block entity at `pos` with `tag`.
    Set { pos: (i32, i32, i32), tag: Tag },
    /// Remove the container block entity at `pos` (broken or cleared).
    Remove { pos: (i32, i32, i32) },
    /// The whole file of the player with `uuid`.
    Player { uuid: [u8; 16], tag: Tag },
}

impl ContainerEdit {
    /// World block position affected by this edit, if it is about a block.
    pub fn pos(&self) -> Option<(i32, i32, i32)> {
        match self {
            Self::Set { pos, .. } | Self::Remove { pos } => Some(*pos),
            Self::Player { .. } => None,
        }
    }

    fn encode(&self) -> io::Result<Vec<u8>> {
        let (kind, pos, payload) = match self {
            Self::Set { pos, tag } => {
                let mut nbt = Vec::new();
                write_root(tag, &mut nbt);
                (KIND_SET, *pos, nbt)
            }
            Self::Remove { pos } => (KIND_REMOVE, *pos, Vec::new()),
            Self::Player { uuid, tag } => {
                let mut payload = uuid.to_vec();
                write_root(tag, &mut payload);
                (KIND_PLAYER, (0, 0, 0), payload)
            }
        };
        encode_record(kind, pos, &payload)
    }
}

/// One framed record: header, payload and CRC.
fn encode_record(kind: u8, (x, y, z): (i32, i32, i32), payload: &[u8]) -> io::Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "container record exceeds size limit",
        ));
    }
    let mut out = Vec::with_capacity(HEADER_BYTES + payload.len() + CRC_BYTES);
    out.push(kind);
    out.extend(x.to_be_bytes());
    out.extend(y.to_be_bytes());
    out.extend(z.to_be_bytes());
    out.extend((payload.len() as u32).to_be_bytes());
    out.extend(payload);
    let crc = crc32fast::hash(&out);
    out.extend(crc.to_be_bytes());
    Ok(out)
}

/// One record read back: an edit, or the end of a tick.
enum Record {
    Edit(ContainerEdit),
    Commit,
}

impl Record {
    fn decode_next(bytes: &[u8]) -> Option<(Self, usize)> {
        if bytes.len() < HEADER_BYTES + CRC_BYTES {
            return None;
        }
        let kind = bytes[0];
        let word = |at: usize| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        let x = i32::from_be_bytes(word(1));
        let y = i32::from_be_bytes(word(5));
        let z = i32::from_be_bytes(word(9));
        let len = u32::from_be_bytes(word(13)) as usize;
        if len > MAX_PAYLOAD_BYTES {
            return None;
        }
        let total = HEADER_BYTES.checked_add(len)?.checked_add(CRC_BYTES)?;
        if bytes.len() < total {
            return None;
        }
        let payload_end = HEADER_BYTES + len;
        let expected_crc = u32::from_be_bytes(word(payload_end));
        if crc32fast::hash(&bytes[..payload_end]) != expected_crc {
            return None;
        }
        let payload = &bytes[HEADER_BYTES..payload_end];
        let edit = match kind {
            KIND_COMMIT if len == 0 => return Some((Self::Commit, total)),
            KIND_SET => {
                let tag = parse_root(payload).ok()?;
                ContainerEdit::Set {
                    pos: (x, y, z),
                    tag,
                }
            }
            KIND_REMOVE if len == 0 => ContainerEdit::Remove { pos: (x, y, z) },
            KIND_PLAYER if len > UUID_BYTES => {
                let (uuid, nbt) = payload.split_at(UUID_BYTES);
                ContainerEdit::Player {
                    uuid: uuid.try_into().ok()?,
                    tag: parse_root(nbt).ok()?,
                }
            }
            _ => return None,
        };
        Some((Self::Edit(edit), total))
    }
}

/// The open container journal of one world.
pub struct ContainerJournal {
    path: PathBuf,
    writer: BufWriter<File>,
    pending: bool,
    stalled: bool,
    /// Bytes in the file, committed or not.
    len: u64,
}

impl ContainerJournal {
    /// Opens (creating if needed) the container journal at `path` and returns
    /// it together with every valid record already in it, oldest first.
    pub fn open(path: &Path) -> io::Result<(Self, Vec<ContainerEdit>)> {
        if let Some(directory) = path.parent() {
            create_dir_durably(directory)?;
        }
        let mut bytes = Vec::new();
        match File::open(path) {
            Ok(mut file) => {
                file.read_to_end(&mut bytes)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                replace_atomically(path, &[])?;
            }
            Err(error) => return Err(error),
        }
        let mut edits = Vec::new();
        let mut tick = Vec::new();
        let mut cursor = 0;
        let mut committed = 0;
        while let Some((record, consumed)) = Record::decode_next(&bytes[cursor..]) {
            cursor += consumed;
            match record {
                Record::Edit(edit) => tick.push(edit),
                Record::Commit => {
                    edits.append(&mut tick);
                    committed = cursor;
                }
            }
        }
        if committed < bytes.len() {
            replace_atomically(path, &[&bytes[..committed]])?;
        }
        let file = OpenOptions::new().append(true).open(path)?;
        Ok((
            Self {
                path: path.to_path_buf(),
                writer: BufWriter::new(file),
                pending: false,
                stalled: false,
                len: committed as u64,
            },
            edits,
        ))
    }

    /// Appends one container edit; made durable on the next `sync`.
    pub fn append(&mut self, edit: &ContainerEdit) -> io::Result<()> {
        if self.stalled {
            return Err(io::Error::other("previous container journal sync failed"));
        }
        let written = edit.encode().and_then(|encoded| self.write(&encoded));
        if written.is_err() {
            // Part of a tick is in the buffer; nothing more may follow it
            // until the journal is reset.
            self.stalled = true;
        }
        written
    }

    /// Ends the records of this tick; replayed only if this record is read.
    pub fn commit(&mut self) -> io::Result<()> {
        if self.stalled {
            return Err(io::Error::other("container journal is stalled"));
        }
        let written =
            encode_record(KIND_COMMIT, (0, 0, 0), &[]).and_then(|encoded| self.write(&encoded));
        if written.is_err() {
            self.stalled = true;
        }
        written
    }

    fn write(&mut self, encoded: &[u8]) -> io::Result<()> {
        self.writer.write_all(encoded)?;
        self.len += encoded.len() as u64;
        self.pending = true;
        Ok(())
    }

    /// Bytes in the journal file.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the journal holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Flushes and syncs every edit appended since the last sync.
    pub fn sync(&mut self) -> io::Result<()> {
        if !self.pending {
            return Ok(());
        }
        let result = self
            .writer
            .flush()
            .and_then(|()| self.writer.get_ref().sync_data());
        match result {
            Ok(()) => {
                self.pending = false;
                self.stalled = false;
                Ok(())
            }
            Err(error) => {
                self.stalled = true;
                Err(error)
            }
        }
    }

    /// Replaces the journal with an empty file after a complete world save.
    pub fn reset(&mut self) -> io::Result<()> {
        replace_atomically(&self.path, &[])?;
        let file = OpenOptions::new().append(true).open(&self.path)?;
        self.writer = BufWriter::new(file);
        self.pending = false;
        self.stalled = false;
        self.len = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::nbt::compound;

    #[test]
    fn replays_set_and_remove_and_drops_torn_tail() {
        let dir = std::env::temp_dir().join(format!(
            "rustmc-cjournal-{}-{}",
            std::process::id(),
            "replay"
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("containers.journal");
        let tag = compound(&[
            ("id", Tag::String("minecraft:chest".to_owned())),
            ("x", Tag::Int(2)),
            ("y", Tag::Int(64)),
            ("z", Tag::Int(3)),
            ("Items", Tag::List(vec![])),
        ]);
        {
            let (mut j, replay) = ContainerJournal::open(&path).expect("open");
            assert!(replay.is_empty());
            j.append(&ContainerEdit::Set {
                pos: (2, 64, 3),
                tag: tag.clone(),
            })
            .expect("append set");
            j.append(&ContainerEdit::Remove { pos: (4, 64, 5) })
                .expect("append remove");
            j.commit().expect("commit");
            j.sync().expect("sync");
        }
        // Append torn garbage bytes simulating a crash mid-write.
        {
            let mut file = OpenOptions::new().append(true).open(&path).expect("open");
            file.write_all(&[1, 0, 0, 0, 7, 99, 88]).expect("garbage");
        }
        let (mut j, replay) = ContainerJournal::open(&path).expect("reopen");
        assert_eq!(
            replay,
            vec![
                ContainerEdit::Set {
                    pos: (2, 64, 3),
                    tag,
                },
                ContainerEdit::Remove { pos: (4, 64, 5) },
            ]
        );
        j.reset().expect("reset");
        let (_, empty) = ContainerJournal::open(&path).expect("after reset");
        assert!(empty.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_player_file_comes_back_with_the_containers_of_the_same_tick() {
        let dir =
            std::env::temp_dir().join(format!("rustmc-cjournal-{}-player", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("containers.journal");
        let player = compound(&[
            ("Health", Tag::Float(20.0)),
            ("Inventory", Tag::List(vec![])),
        ]);
        let uuid = [7; 16];
        {
            let (mut journal, _) = ContainerJournal::open(&path).expect("open");
            journal
                .append(&ContainerEdit::Remove { pos: (1, 2, 3) })
                .expect("remove");
            journal
                .append(&ContainerEdit::Player {
                    uuid,
                    tag: player.clone(),
                })
                .expect("player");
            journal.commit().expect("commit");
            journal.sync().expect("sync");
        }
        let (_, replay) = ContainerJournal::open(&path).expect("reopen");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            replay,
            [
                ContainerEdit::Remove { pos: (1, 2, 3) },
                ContainerEdit::Player { uuid, tag: player }
            ]
        );
        assert_eq!(replay[1].pos(), None);
    }

    #[test]
    fn records_after_the_last_commit_are_not_replayed() {
        let dir =
            std::env::temp_dir().join(format!("rustmc-cjournal-{}-commit", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("containers.journal");
        {
            let (mut journal, _) = ContainerJournal::open(&path).expect("open");
            journal
                .append(&ContainerEdit::Remove { pos: (1, 2, 3) })
                .expect("first");
            journal.commit().expect("commit");
            // A tick cut short: its records must not come back without the rest.
            journal
                .append(&ContainerEdit::Remove { pos: (4, 5, 6) })
                .expect("second");
            journal.sync().expect("sync");
        }
        let (journal, replay) = ContainerJournal::open(&path).expect("reopen");
        let committed = journal.len();
        drop(journal);
        let on_disk = std::fs::metadata(&path).expect("file").len();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(replay, [ContainerEdit::Remove { pos: (1, 2, 3) }]);
        assert_eq!(on_disk, committed);
    }
}
