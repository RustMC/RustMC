//! The two journals of RustMC 0.2 and earlier.
//!
//! Why: a server that crashed and is then updated still has its last changes
//! in the old files, and they must not be lost.
//! Done: `journal.bin` with blocks (x, y, z, state and a CRC-32, four bytes
//! each) and `containers.journal`, whose records are the same as today's.
//! TODO: remove this once nobody updates from 0.2 any more.
//!
//! Sources: RustMC's own formats, `storage/journal.rs` and
//! `storage/container_journal.rs` in version 0.2.

use std::fs;
use std::io;
use std::path::Path;

use super::{BlockEdit, Edit, KIND_COMMIT, committed, encode_record};

const BLOCKS: &str = "journal.bin";
const CONTAINERS: &str = "containers.journal";
const BLOCK_RECORD_BYTES: usize = 20;

fn read_file(directory: &Path, name: &str) -> io::Result<Vec<u8>> {
    match fs::read(directory.join(name)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read,
    }
}

/// The changes in the old files of `directory` as today's records. The old
/// server replayed blocks first and then containers.
pub(super) fn read(directory: &Path) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let blocks = read_file(directory, BLOCKS)?;
    for record in blocks.as_chunks::<BLOCK_RECORD_BYTES>().0 {
        let word = |at: usize| [record[at], record[at + 1], record[at + 2], record[at + 3]];
        if crc32fast::hash(&record[..16]).to_be_bytes() != word(16) {
            break;
        }
        Edit::Block(BlockEdit {
            x: i32::from_be_bytes(word(0)),
            y: i32::from_be_bytes(word(4)),
            z: i32::from_be_bytes(word(8)),
            state: u32::from_be_bytes(word(12)),
        })
        .encode(&mut out)?;
    }
    if !out.is_empty() {
        encode_record(KIND_COMMIT, (0, 0, 0), &[], &mut out)?;
    }
    let containers = read_file(directory, CONTAINERS)?;
    out.extend(&containers[..committed(&containers).1]);
    Ok(out)
}

/// Deletes the old files.
pub(super) fn remove(directory: &Path) -> io::Result<()> {
    for name in [BLOCKS, CONTAINERS] {
        match fs::remove_file(directory.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}
