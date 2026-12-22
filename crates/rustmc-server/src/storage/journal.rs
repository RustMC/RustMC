//! The world's journal: every change of a tick, made durable together.
//!
//! Why: chunk and player files are written only at an autosave and when a
//! player leaves. After a crash the world has to continue where it was, and a
//! placed block, the chest next to it and the inventory they came from have to
//! agree, or items are doubled or lost.
//! Done: one file for blocks, containers, players, items on the ground, animals
//! and monsters; the
//! records of a tick end with a commit record and are written and synced in one
//! go, so a tick is replayed whole or not at all; a write that failed is
//! repeated from the same place, so half a record never stands before a good
//! one; compaction to the newest record of each block, container, player and
//! entity; taking over the two journals of earlier versions.
//!
//! Sources: RustMC's own format. A record is its kind (1 byte), x, y and z (4
//! each), the length of its content (4), the content and a CRC-32 of all of
//! that (4), numbers in big-endian order.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::nbt::{Tag, parse_root, write_root};
use super::region_file::{create_dir_durably, replace_atomically};
use crate::server::world::view::chunk_of_block;

mod legacy;

/// Largest content of one record: a whole player file, whose items may carry
/// large components, must fit.
const MAX_CONTENT_BYTES: usize = 8 * 1024 * 1024;
const KIND_SET: u8 = 1;
const KIND_REMOVE: u8 = 2;
const KIND_PLAYER: u8 = 3;
/// Ends the records of one tick; records after the last one are dropped.
const KIND_COMMIT: u8 = 4;
const KIND_BLOCK: u8 = 5;
const KIND_ENTITY: u8 = 6;
/// The names in the content of a record of [`KIND_ENTITY`].
const ENTITY: &str = "Entity";
const SAVED_IN: &str = "SavedIn";
const UUID_BYTES: usize = 16;
/// Kind (1), x, y and z (12) and the length of the content (4).
const HEADER_BYTES: usize = 17;
const CRC_BYTES: usize = 4;

/// One change of a block state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockEdit {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub state: u32,
}

/// One change in the journal.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    Block(BlockEdit),
    /// The container at `pos` now is the block entity `tag`.
    Set {
        pos: (i32, i32, i32),
        tag: Tag,
    },
    /// There is no container at `pos` any more.
    Remove {
        pos: (i32, i32, i32),
    },
    /// The whole file of a player as of this tick.
    Player {
        uuid: [u8; UUID_BYTES],
        tag: Tag,
    },
    /// An entity of `chunk` as of this tick, or that it is gone.
    Entity {
        uuid: [u8; UUID_BYTES],
        chunk: (i32, i32),
        /// The chunk whose entity file has it, which can be another one.
        saved_in: Option<(i32, i32)>,
        tag: Option<Tag>,
    },
}

/// What a record is about; a newer record replaces an older one with the
/// same subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Subject {
    Block((i32, i32, i32)),
    Container((i32, i32, i32)),
    Player([u8; UUID_BYTES]),
    Entity([u8; UUID_BYTES]),
}

impl Edit {
    /// The block of the change; none for a player or an entity.
    pub const fn pos(&self) -> Option<(i32, i32, i32)> {
        match self {
            Self::Block(edit) => Some((edit.x, edit.y, edit.z)),
            Self::Set { pos, .. } | Self::Remove { pos } => Some(*pos),
            Self::Player { .. } | Self::Entity { .. } => None,
        }
    }

    /// The chunks that have to be loaded to apply the change.
    pub fn chunks(&self) -> impl Iterator<Item = (i32, i32)> {
        let (first, second) = match self {
            Self::Entity {
                chunk, saved_in, ..
            } => (Some(*chunk), *saved_in),
            other => (other.pos().map(chunk_of_block), None),
        };
        first.into_iter().chain(second)
    }

    fn encode(&self, out: &mut Vec<u8>) -> io::Result<()> {
        match self {
            Self::Block(edit) => encode_record(
                KIND_BLOCK,
                (edit.x, edit.y, edit.z),
                &edit.state.to_be_bytes(),
                out,
            ),
            Self::Set { pos, tag } => {
                let mut nbt = Vec::new();
                write_root(tag, &mut nbt);
                encode_record(KIND_SET, *pos, &nbt, out)
            }
            Self::Remove { pos } => encode_record(KIND_REMOVE, *pos, &[], out),
            Self::Player { uuid, tag } => {
                let mut content = uuid.to_vec();
                write_root(tag, &mut content);
                encode_record(KIND_PLAYER, (0, 0, 0), &content, out)
            }
            Self::Entity {
                uuid,
                chunk,
                saved_in,
                tag,
            } => {
                let mut root = BTreeMap::new();
                if let Some((x, z)) = saved_in {
                    root.insert(SAVED_IN.to_owned(), Tag::IntArray(vec![*x, *z]));
                }
                if let Some(tag) = tag {
                    root.insert(ENTITY.to_owned(), tag.clone());
                }
                let mut content = uuid.to_vec();
                write_root(&Tag::Compound(root), &mut content);
                encode_record(KIND_ENTITY, (chunk.0, 0, chunk.1), &content, out)
            }
        }
    }
}

/// Appends one record to `out`, or nothing when its content is too large.
fn encode_record(
    kind: u8,
    (x, y, z): (i32, i32, i32),
    content: &[u8],
    out: &mut Vec<u8>,
) -> io::Result<()> {
    if content.len() > MAX_CONTENT_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a journal record exceeds the size limit",
        ));
    }
    let start = out.len();
    out.push(kind);
    out.extend(x.to_be_bytes());
    out.extend(y.to_be_bytes());
    out.extend(z.to_be_bytes());
    out.extend((content.len() as u32).to_be_bytes());
    out.extend(content);
    let crc = crc32fast::hash(&out[start..]);
    out.extend(crc.to_be_bytes());
    Ok(())
}

/// A whole record in a journal's bytes.
struct Record<'a> {
    kind: u8,
    pos: (i32, i32, i32),
    content: &'a [u8],
    /// Where the record stands, header and CRC included.
    range: Range<usize>,
}

impl<'a> Record<'a> {
    /// The record at `at`; none when it was cut off or damaged.
    fn read(bytes: &'a [u8], at: usize) -> Option<Self> {
        let rest = &bytes[at..];
        let word = |at: usize| Some([rest[at], rest[at + 1], rest[at + 2], rest[at + 3]]);
        if rest.len() < HEADER_BYTES + CRC_BYTES {
            return None;
        }
        let length = u32::from_be_bytes(word(13)?) as usize;
        let content_end = HEADER_BYTES.checked_add(length)?;
        let content = rest.get(HEADER_BYTES..content_end)?;
        let crc = rest.get(content_end..content_end.checked_add(CRC_BYTES)?)?;
        if crc32fast::hash(&rest[..content_end]).to_be_bytes() != crc {
            return None;
        }
        Some(Self {
            kind: rest[0],
            pos: (
                i32::from_be_bytes(word(1)?),
                i32::from_be_bytes(word(5)?),
                i32::from_be_bytes(word(9)?),
            ),
            content,
            range: at..at + content_end + CRC_BYTES,
        })
    }

    fn subject(&self) -> io::Result<Subject> {
        match self.kind {
            KIND_BLOCK => Ok(Subject::Block(self.pos)),
            KIND_SET | KIND_REMOVE => Ok(Subject::Container(self.pos)),
            KIND_PLAYER | KIND_ENTITY => {
                let uuid = *self.content.first_chunk().ok_or_else(unknown)?;
                Ok(match self.kind {
                    KIND_PLAYER => Subject::Player(uuid),
                    _ => Subject::Entity(uuid),
                })
            }
            _ => Err(unknown()),
        }
    }

    fn edit(&self) -> io::Result<Edit> {
        let tag = |nbt| parse_root(nbt).map_err(|_| unknown());
        match (self.kind, self.content) {
            (KIND_BLOCK, content) => Ok(Edit::Block(BlockEdit {
                x: self.pos.0,
                y: self.pos.1,
                z: self.pos.2,
                state: u32::from_be_bytes(content.try_into().map_err(|_| unknown())?),
            })),
            (KIND_SET, nbt) => Ok(Edit::Set {
                pos: self.pos,
                tag: tag(nbt)?,
            }),
            (KIND_ENTITY, content) => {
                let (uuid, nbt) = content.split_first_chunk().ok_or_else(unknown)?;
                let Tag::Compound(mut root) = tag(nbt)? else {
                    return Err(unknown());
                };
                let saved_in = match root.remove(SAVED_IN) {
                    Some(Tag::IntArray(at)) => match at.as_slice() {
                        [x, z] => Some((*x, *z)),
                        _ => return Err(unknown()),
                    },
                    Some(_) => return Err(unknown()),
                    None => None,
                };
                Ok(Edit::Entity {
                    uuid: *uuid,
                    chunk: (self.pos.0, self.pos.2),
                    saved_in,
                    tag: root.remove(ENTITY),
                })
            }
            (KIND_REMOVE, []) => Ok(Edit::Remove { pos: self.pos }),
            (KIND_PLAYER, content) => {
                let (uuid, nbt) = content.split_first_chunk().ok_or_else(unknown)?;
                Ok(Edit::Player {
                    uuid: *uuid,
                    tag: tag(nbt)?,
                })
            }
            _ => Err(unknown()),
        }
    }
}

/// A record that is whole but not understood. Going on would drop it and
/// everything after it, so the server does not start instead.
fn unknown() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "the journal holds a record this version does not know; start the version that wrote it once and stop it, which empties the journal",
    )
}

/// The records of all whole ticks in `bytes`, oldest first, and where the
/// last of those ticks ends.
fn committed(bytes: &[u8]) -> (Vec<Record<'_>>, usize) {
    let (mut records, mut whole, mut at, mut end) = (Vec::new(), 0, 0, 0);
    while let Some(record) = Record::read(bytes, at) {
        at = record.range.end;
        if record.kind == KIND_COMMIT {
            (whole, end) = (records.len(), at);
        } else {
            records.push(record);
        }
    }
    records.truncate(whole);
    (records, end)
}

/// Not in append mode, in which Windows does not let a file be cut.
fn open_for_writing(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).open(path)
}

/// The open journal of one world.
pub struct Journal {
    path: PathBuf,
    file: File,
    /// Bytes of whole ticks in the file.
    len: u64,
    /// The records of this tick, which are not in the file yet.
    tick: Vec<u8>,
    /// The last write failed; nothing new is taken until one succeeds.
    stalled: bool,
}

impl Journal {
    /// Opens (creating if needed) the journal in `directory` and returns it
    /// with every change of a whole tick in it, oldest first. Changes in the
    /// journals of earlier versions are moved into it.
    pub fn open(directory: &Path) -> io::Result<(Self, Vec<Edit>)> {
        create_dir_durably(directory)?;
        let path = directory.join("world.journal");
        let found = match fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let mut bytes = found.clone().unwrap_or_default();
        let (_, end) = committed(&bytes);
        bytes.truncate(end);
        // If the last start moved them but could not delete the old files,
        // the same changes are applied twice, which changes nothing.
        let earlier = legacy::read(directory)?;
        bytes.extend(&earlier);
        let edits = committed(&bytes)
            .0
            .iter()
            .map(Record::edit)
            .collect::<io::Result<_>>()?;
        if found.as_ref() != Some(&bytes) {
            replace_atomically(&path, &[&bytes])?;
        }
        legacy::remove(directory)?;
        Ok((
            Self {
                file: open_for_writing(&path)?,
                path,
                len: bytes.len() as u64,
                tick: Vec::new(),
                stalled: false,
            },
            edits,
        ))
    }

    /// Takes a change; it is durable after the next [`Self::sync`]. Refused
    /// while the last write failed, so changes do not pile up that a crash
    /// would lose.
    pub fn append(&mut self, edit: &Edit) -> io::Result<()> {
        if self.stalled {
            return Err(io::Error::other("the journal cannot be written"));
        }
        edit.encode(&mut self.tick)
    }

    /// Whether the last write failed.
    pub const fn is_stalled(&self) -> bool {
        self.stalled
    }

    /// Ends the tick: writes its changes, if any, and waits for the disk.
    pub fn sync(&mut self) -> io::Result<()> {
        if self.tick.is_empty() && !self.stalled {
            return Ok(());
        }
        let was_stalled = std::mem::replace(&mut self.stalled, true);
        if was_stalled {
            // Part of the tick may be in the file already, and the file may
            // have been replaced since it was opened.
            self.file = open_for_writing(&self.path)?;
            self.file.set_len(self.len)?;
        } else {
            encode_record(KIND_COMMIT, (0, 0, 0), &[], &mut self.tick)?;
        }
        self.file.seek(SeekFrom::Start(self.len))?;
        self.file.write_all(&self.tick)?;
        self.file.sync_data()?;
        self.len += self.tick.len() as u64;
        self.tick.clear();
        self.stalled = false;
        Ok(())
    }

    /// Bytes of the whole ticks in the file.
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// Whether the file holds no change.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Starts the file over with the newest record of each subject for which
    /// `keep` is true. A tick whose write failed is included.
    pub fn retain(&mut self, keep: impl Fn(Subject) -> bool) -> io::Result<()> {
        if self.len == 0 && self.tick.is_empty() {
            return Ok(());
        }
        let mut bytes = fs::read(&self.path)?;
        bytes.truncate(usize::try_from(self.len).unwrap_or(usize::MAX));
        bytes.extend(&self.tick);
        if !self.stalled && !self.tick.is_empty() {
            encode_record(KIND_COMMIT, (0, 0, 0), &[], &mut bytes)?;
        }
        let (records, _) = committed(&bytes);
        let mut newest = HashMap::with_capacity(records.len());
        for (index, record) in records.iter().enumerate() {
            let subject = record.subject()?;
            if keep(subject) {
                newest.insert(subject, index);
            }
        }
        let mut order: Vec<usize> = newest.into_values().collect();
        order.sort_unstable();
        let mut kept = Vec::new();
        for index in order {
            kept.extend(&bytes[records[index].range.clone()]);
        }
        if !kept.is_empty() {
            encode_record(KIND_COMMIT, (0, 0, 0), &[], &mut kept)?;
        }
        replace_atomically(&self.path, &[&kept])?;
        self.len = kept.len() as u64;
        self.tick.clear();
        // Until it is open, writes would go to the file that was replaced.
        self.stalled = true;
        self.file = open_for_writing(&self.path)?;
        self.stalled = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
