//! Crash-safe append-only journal of chest and barrel content changes.
//!
//! Why: Anvil region files are rewritten only at autosave and shutdown; this
//! journal makes container edits durable each tick alongside the block-edit
//! journal so a crash loses at most the tick in progress.
//! Done: length-prefixed NBT records with a CRC-32 per record, synced once per
//! tick, replayed on startup while dropping any torn tail, and reset after a
//! complete save.
//! Not done: compaction between autosaves.
//!
//! Sources: RustMC internal design modeled on `storage/journal.rs`.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use super::nbt::{Tag, parse_root, write_root};
use super::region_file::{create_dir_durably, replace_atomically};

/// Maximum encoded payload length for a single container journal record.
const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;
const KIND_SET: u8 = 1;
const KIND_REMOVE: u8 = 2;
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
}

impl ContainerEdit {
    /// World block position affected by this edit.
    pub fn pos(&self) -> (i32, i32, i32) {
        match self {
            Self::Set { pos, .. } | Self::Remove { pos } => *pos,
        }
    }

    fn encode(&self) -> io::Result<Vec<u8>> {
        let (kind, (x, y, z), payload) = match self {
            Self::Set { pos, tag } => {
                let mut nbt = Vec::new();
                write_root(tag, &mut nbt);
                (KIND_SET, *pos, nbt)
            }
            Self::Remove { pos } => (KIND_REMOVE, *pos, Vec::new()),
        };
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
        out.extend(&payload);
        let crc = crc32fast::hash(&out);
        out.extend(crc.to_be_bytes());
        Ok(out)
    }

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
            KIND_SET => {
                let tag = parse_root(payload).ok()?;
                Self::Set {
                    pos: (x, y, z),
                    tag,
                }
            }
            KIND_REMOVE if len == 0 => Self::Remove { pos: (x, y, z) },
            _ => return None,
        };
        Some((edit, total))
    }
}

/// The open container journal of one world.
pub struct ContainerJournal {
    path: PathBuf,
    writer: BufWriter<File>,
    pending: bool,
    stalled: bool,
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
        let mut cursor = 0;
        while let Some((edit, consumed)) = ContainerEdit::decode_next(&bytes[cursor..]) {
            edits.push(edit);
            cursor += consumed;
        }
        if cursor < bytes.len() {
            replace_atomically(path, &[&bytes[..cursor]])?;
        }
        let file = OpenOptions::new().append(true).open(path)?;
        Ok((
            Self {
                path: path.to_path_buf(),
                writer: BufWriter::new(file),
                pending: false,
                stalled: false,
            },
            edits,
        ))
    }

    /// Appends one container edit; made durable on the next `sync`.
    pub fn append(&mut self, edit: &ContainerEdit) -> io::Result<()> {
        if self.stalled {
            return Err(io::Error::other("previous container journal sync failed"));
        }
        let encoded = edit.encode()?;
        self.writer.write_all(&encoded)?;
        self.pending = true;
        Ok(())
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
}
