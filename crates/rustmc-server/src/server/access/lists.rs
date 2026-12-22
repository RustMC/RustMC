//! Reading and writing the list files of `access`.
//!
//! Why: people edit these files by hand, and a slip must not cost them the
//! list or let banned players in.
//! Done: lists are read entry by entry; the caller decides whether the server
//! starts without a damaged one; a file that was not read in full is kept under
//! another name before it is replaced.
//!
//! Sources: which damage stops the official Java 26.3 server and which it
//! skips is measured (docs/provenance/whitelist-and-bans.md); keeping the file
//! is RustMC's own.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::AccessError;
use crate::server::log;
use crate::storage::region_file::replace_atomically;

/// Turns one element of the file into an entry, or says what is wrong with it.
type Parse<T> = fn(&Value) -> Result<T, &'static str>;

/// What a file holds, and what in it could not be read.
struct Contents<T> {
    entries: Vec<T>,
    /// Why nothing at all could be read.
    damage: Option<String>,
    /// The place of each unreadable entry and what is wrong with it.
    skipped: Vec<(usize, &'static str)>,
}

impl<T> Contents<T> {
    fn of(bytes: &[u8], parse: Parse<T>) -> Self {
        let mut contents = Self {
            entries: Vec::new(),
            damage: None,
            skipped: Vec::new(),
        };
        if bytes.trim_ascii().is_empty() {
            return contents;
        }
        match serde_json::from_slice(bytes) {
            Ok(Value::Array(list)) if !list.iter().all(Value::is_object) => {
                contents.damage = Some("not every entry is a JSON object".to_owned());
            }
            Ok(Value::Array(list)) => {
                for (index, entry) in list.iter().enumerate() {
                    match parse(entry) {
                        Ok(entry) => contents.entries.push(entry),
                        Err(problem) => contents.skipped.push((index, problem)),
                    }
                }
            }
            Ok(_) => contents.damage = Some("not a JSON array".to_owned()),
            Err(error) => contents.damage = Some(error.to_string()),
        }
        contents
    }

    fn is_complete(&self) -> bool {
        self.damage.is_none() && self.skipped.is_empty()
    }
}

/// Reads a list. A missing or empty file is an empty list, and an entry
/// without its fields is logged and skipped. Anything else that is not a list of
/// entries is an error, and the file stays as it is.
pub(super) fn load_list<T>(path: &Path, parse: Parse<T>) -> Result<Vec<T>, AccessError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(AccessError::Io(path.to_path_buf(), error)),
    };
    let contents = Contents::of(&bytes, parse);
    if let Some(what) = contents.damage {
        return Err(AccessError::Malformed(path.to_path_buf(), what));
    }
    for (index, problem) in &contents.skipped {
        log::event(
            "access_entry_skipped",
            &[
                ("path", &path.display()),
                ("index", index),
                ("problem", problem),
            ],
        );
    }
    Ok(contents.entries)
}

/// Replaces a list. What is in the file now is kept if any of it could not be
/// read; if it cannot be kept, the file stays as it is.
pub(super) fn write_list<T>(
    path: &Path,
    list: &[Value],
    parse: Parse<T>,
) -> Result<(), AccessError> {
    let text = serde_json::to_string_pretty(list)
        .map_err(|e| AccessError::Malformed(path.to_path_buf(), e.to_string()))?;
    keep_if_damaged(path, parse)
        .and_then(|()| replace_atomically(path, &[text.as_bytes()]))
        .map_err(|e| AccessError::Io(path.to_path_buf(), e))
}

fn keep_if_damaged<T>(path: &Path, parse: Parse<T>) -> io::Result<()> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if Contents::of(&bytes, parse).is_complete() {
        return Ok(());
    }
    let kept = keep(path, &bytes)?;
    log::event(
        "access_list_kept",
        &[
            ("path", &path.display()),
            ("kept_as", &kept.display()),
            ("reason", &"not everything in it could be read"),
        ],
    );
    Ok(())
}

/// Writes `bytes`, the contents of `path`, to a new file next to it, which is
/// open to the same people.
fn keep(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    for number in 1u32.. {
        let mut name = path.as_os_str().to_owned();
        name.push(match number {
            1 => ".damaged".to_owned(),
            _ => format!(".damaged-{number}"),
        });
        let kept = PathBuf::from(name);
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&kept) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        file.set_permissions(fs::metadata(path)?.permissions())?;
        file.write_all(bytes)?;
        file.sync_all()?;
        return Ok(kept);
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests;
