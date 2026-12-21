//! Server access control: `whitelist.json` and `banned-players.json`.
//!
//! Why: server operators need to restrict joins to approved players, keep
//! banned players out across restarts, and interoperate with vanilla's JSON
//! files so lists carry over without re-entry.
//! Done: loading, reloading, and atomically writing `whitelist.json` and
//! `banned-players.json` in vanilla's JSON format; entries match players by
//! UUID only, as vanilla's lists do; a malformed file or entry is logged and
//! skipped, as vanilla does; timed bans and their expiry; the 26.3 login
//! disconnect components, also as network NBT for a refusal at join;
//! operator whitelist bypass; sharing between login threads and the game loop.
//! TODO: IP bans (`banned-ips.json`, `/ban-ip`, `/pardon-ip`).
//!
//! Sources: `whitelist.json`, `banned-players.json`, login disconnect JSON
//! payloads, op whitelist bypass, and command replies measured directly on the
//! official Java 26.3 server (docs/PROVENANCE.md). Dates use the `jiff` crate.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use jiff::Timestamp;
use jiff::fmt::strtime;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};

use crate::java_wire::{WireError, put_nbt_string_payload};
use crate::net::identity::{GameProfile, uuid_text};
use crate::net::login::AccessCheck;
use crate::server::log;
use crate::storage::region_file::replace_atomically;

/// Vanilla's default whitelist file name.
pub const DEFAULT_WHITELIST_FILE: &str = "whitelist.json";
/// Vanilla's default player-ban file name.
pub const DEFAULT_BANNED_PLAYERS_FILE: &str = "banned-players.json";
/// Vanilla's default ban reason when none is given.
pub const DEFAULT_BAN_REASON: &str = "Banned by an operator.";
/// Vanilla's sentinel expiry string for permanent bans.
pub const EXPIRES_FOREVER: &str = "forever";
/// Vanilla's `source` for an entry that names none.
pub const UNKNOWN_SOURCE: &str = "(Unknown)";
/// Layout of `created` and `expires` in the file (vanilla `yyyy-MM-dd HH:mm:ss Z`).
const FILE_DATE_FORMAT: &str = "%Y-%m-%d %H:%M:%S %z";
/// Layout of the expiry in the ban message (vanilla `yyyy-MM-dd HH:mm:ss z`).
const MESSAGE_DATE_FORMAT: &str = "%Y-%m-%d %H:%M:%S %Z";

/// One entry in `whitelist.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhitelistEntry {
    pub uuid: [u8; 16],
    pub name: String,
}

/// One entry in `banned-players.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanEntry {
    pub uuid: [u8; 16],
    pub name: String,
    pub created: Timestamp,
    pub source: String,
    /// `None` is a permanent ban (`"forever"`).
    pub expires: Option<Timestamp>,
    /// `None` corresponds to vanilla's default reason (`DEFAULT_BAN_REASON`).
    pub reason: Option<String>,
}

impl BanEntry {
    /// Human-readable ban reason, falling back to vanilla's default.
    pub fn display_reason(&self) -> &str {
        self.reason.as_deref().unwrap_or(DEFAULT_BAN_REASON)
    }

    /// Whether this ban has run out at `now`.
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expires.is_some_and(|expires| expires < now)
    }
}

/// Why a player may not join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotWhitelisted,
    Banned {
        /// `None` is vanilla's default reason.
        reason: Option<String>,
        /// When a timed ban ends.
        expires: Option<Timestamp>,
    },
}

/// A text component as far as refusals need one.
enum Text {
    Translate {
        key: &'static str,
        with: Vec<Text>,
        extra: Vec<Text>,
    },
    Literal(String),
}

impl Refusal {
    fn component(&self) -> Text {
        match self {
            Self::NotWhitelisted => Text::Translate {
                key: "multiplayer.disconnect.not_whitelisted",
                with: Vec::new(),
                extra: Vec::new(),
            },
            Self::Banned { reason, expires } => {
                let reason = match reason {
                    Some(custom) => Text::Literal(custom.clone()),
                    None => Text::Translate {
                        key: "multiplayer.disconnect.banned.reason.default",
                        with: Vec::new(),
                        extra: Vec::new(),
                    },
                };
                let extra = expires
                    .map(|expires| Text::Translate {
                        key: "multiplayer.disconnect.banned.expiration",
                        with: vec![Text::Literal(format_date(expires, MESSAGE_DATE_FORMAT))],
                        extra: Vec::new(),
                    })
                    .into_iter()
                    .collect();
                Text::Translate {
                    key: "multiplayer.disconnect.banned.reason",
                    with: vec![reason],
                    extra,
                }
            }
        }
    }

    /// The JSON text component for `login_disconnect`.
    pub fn to_json(&self) -> String {
        text_json(&self.component()).to_string()
    }

    /// The network NBT text component for a play-state `disconnect`.
    pub fn to_network_nbt(&self) -> Result<Vec<u8>, WireError> {
        let mut out = vec![TAG_COMPOUND];
        put_nbt_compound_body(&self.component(), &mut out)?;
        Ok(out)
    }
}

fn text_json(text: &Text) -> Value {
    match text {
        // A plain argument is a JSON string, as the official server sends it.
        Text::Literal(text) => Value::String(text.clone()),
        Text::Translate { key, with, extra } => {
            let mut object = Map::new();
            object.insert("translate".to_owned(), Value::String((*key).to_owned()));
            if !with.is_empty() {
                object.insert(
                    "with".to_owned(),
                    Value::Array(with.iter().map(text_json).collect()),
                );
            }
            if !extra.is_empty() {
                object.insert(
                    "extra".to_owned(),
                    Value::Array(extra.iter().map(text_json).collect()),
                );
            }
            Value::Object(object)
        }
    }
}

const TAG_END: u8 = 0;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;

/// Writes the entries of `text` as a network NBT compound body. NBT lists
/// hold one tag type, so every list element is a compound (`{"text": ...}`
/// for a literal). Over-long strings are an error, never cut short.
fn put_nbt_compound_body(text: &Text, out: &mut Vec<u8>) -> Result<(), WireError> {
    match text {
        Text::Literal(text) => {
            out.push(TAG_STRING);
            put_nbt_string_payload("text", out)?;
            put_nbt_string_payload(text, out)?;
        }
        Text::Translate { key, with, extra } => {
            out.push(TAG_STRING);
            put_nbt_string_payload("translate", out)?;
            put_nbt_string_payload(key, out)?;
            for (name, list) in [("with", with), ("extra", extra)] {
                if list.is_empty() {
                    continue;
                }
                out.push(TAG_LIST);
                put_nbt_string_payload(name, out)?;
                out.push(TAG_COMPOUND);
                let count = i32::try_from(list.len()).map_err(|_| WireError::TooLong {
                    length: list.len(),
                    max: i32::MAX as usize,
                })?;
                out.extend_from_slice(&count.to_be_bytes());
                for element in list {
                    put_nbt_compound_body(element, out)?;
                }
            }
        }
    }
    out.push(TAG_END);
    Ok(())
}

/// Why an access-control file could not be saved.
#[derive(Debug)]
pub enum AccessError {
    Io(PathBuf, std::io::Error),
    Malformed(PathBuf, String),
}

impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Malformed(path, what) => write!(f, "{}: {what}", path.display()),
        }
    }
}

/// In-memory whitelist, player ban list, and operator-bypass set backed by
/// vanilla's `whitelist.json` and `banned-players.json`.
#[derive(Debug)]
pub struct AccessControl {
    whitelist_enabled: bool,
    enforce_whitelist: bool,
    whitelist_path: PathBuf,
    whitelist: Vec<WhitelistEntry>,
    bans_path: PathBuf,
    bans: Vec<BanEntry>,
    op_uuids: HashSet<[u8; 16]>,
}

impl AccessControl {
    /// Loads `whitelist.json` and `banned-players.json`. A missing file starts
    /// empty; an unreadable or malformed one is logged and starts empty, and
    /// a malformed entry is logged and skipped, as on the official server.
    pub fn load(
        whitelist_path: &Path,
        bans_path: &Path,
        whitelist_enabled: bool,
        enforce_whitelist: bool,
        op_uuids: impl IntoIterator<Item = [u8; 16]>,
    ) -> Self {
        Self {
            whitelist_enabled,
            enforce_whitelist,
            whitelist_path: whitelist_path.to_path_buf(),
            whitelist: load_list(whitelist_path, parse_whitelist_entry),
            bans_path: bans_path.to_path_buf(),
            bans: load_list(bans_path, parse_ban_entry),
            op_uuids: op_uuids.into_iter().collect(),
        }
    }

    /// Whether `profile` may join, and if not, why.
    pub fn check(&self, profile: &GameProfile) -> Option<Refusal> {
        if let Some(ban) = self.find_active_ban(&profile.uuid, Timestamp::now()) {
            return Some(Refusal::Banned {
                reason: ban.reason.clone(),
                expires: ban.expires,
            });
        }
        if self.whitelist_enabled && !self.is_whitelisted_or_op(&profile.uuid) {
            return Some(Refusal::NotWhitelisted);
        }
        None
    }

    /// Whether a player passes the whitelist: listed by UUID, or an operator.
    pub fn is_whitelisted_or_op(&self, uuid: &[u8; 16]) -> bool {
        self.op_uuids.contains(uuid) || self.whitelist.iter().any(|e| e.uuid == *uuid)
    }

    pub fn whitelist_enabled(&self) -> bool {
        self.whitelist_enabled
    }

    pub fn enforce_whitelist(&self) -> bool {
        self.enforce_whitelist
    }

    /// Turns the whitelist on or off; returns `true` if the state changed.
    pub fn set_whitelist_enabled(&mut self, enabled: bool) -> bool {
        if self.whitelist_enabled == enabled {
            return false;
        }
        self.whitelist_enabled = enabled;
        true
    }

    /// Names on the whitelist, in file order.
    pub fn whitelist_names(&self) -> Vec<String> {
        self.whitelist.iter().map(|e| e.name.clone()).collect()
    }

    /// The UUID stored for `name` on the whitelist (case-insensitive), used
    /// to name players who are neither online nor resolvable otherwise.
    pub fn whitelisted_uuid(&self, name: &str) -> Option<[u8; 16]> {
        self.whitelist
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| e.uuid)
    }

    /// The UUID stored for `name` in the ban list (case-insensitive).
    pub fn banned_uuid(&self, name: &str) -> Option<[u8; 16]> {
        self.bans
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| e.uuid)
    }

    /// Active (non-expired) player bans.
    pub fn active_bans(&self) -> Vec<BanEntry> {
        let now = Timestamp::now();
        self.bans
            .iter()
            .filter(|b| !b.is_expired(now))
            .cloned()
            .collect()
    }

    /// Keeps operator whitelist-bypass state aligned with `ops.json`.
    pub fn sync_op(&mut self, uuid: [u8; 16], is_op: bool) {
        if is_op {
            self.op_uuids.insert(uuid);
        } else {
            self.op_uuids.remove(&uuid);
        }
    }

    fn find_active_ban(&self, uuid: &[u8; 16], now: Timestamp) -> Option<&BanEntry> {
        self.bans
            .iter()
            .find(|e| e.uuid == *uuid && !e.is_expired(now))
    }
}

/// Shared handle used by both login threads (`AccessCheck`) and the game loop.
///
/// A change to a list is planned under a read lock, written to disk, and then
/// swapped in, so logins never wait for the disk. Changes take turns, so two
/// at once cannot undo each other.
#[derive(Debug, Clone)]
pub struct SharedAccess {
    lists: Arc<RwLock<AccessControl>>,
    changing: Arc<Mutex<()>>,
}

impl SharedAccess {
    pub fn new(control: AccessControl) -> Self {
        Self {
            lists: Arc::new(RwLock::new(control)),
            changing: Arc::new(Mutex::new(())),
        }
    }

    /// Held from planning a change to a list until it is swapped in.
    fn change_lock(&self) -> MutexGuard<'_, ()> {
        // The guarded value is empty, so a panic cannot leave it half changed.
        self.changing.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn read<R>(&self, f: impl FnOnce(&AccessControl) -> R) -> R {
        let guard = self.lists.read().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn write<R>(&self, f: impl FnOnce(&mut AccessControl) -> R) -> R {
        let mut guard = self.lists.write().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    /// Adds a player to `whitelist.json`; returns `false` if already listed.
    pub fn whitelist_add(&self, uuid: [u8; 16], name: &str) -> Result<bool, AccessError> {
        let _turn = self.change_lock();
        let plan = self.read(|c| {
            (!c.whitelist.iter().any(|e| e.uuid == uuid)).then(|| {
                let mut next = c.whitelist.clone();
                next.push(WhitelistEntry {
                    uuid,
                    name: name.to_owned(),
                });
                (c.whitelist_path.clone(), next)
            })
        });
        let Some((path, next)) = plan else {
            return Ok(false);
        };
        save_whitelist_file(&path, &next)?;
        self.write(|c| c.whitelist = next);
        Ok(true)
    }

    /// Removes every whitelist entry for `uuid`; returns the stored name if
    /// one was removed.
    pub fn whitelist_remove(&self, uuid: [u8; 16]) -> Result<Option<String>, AccessError> {
        let _turn = self.change_lock();
        let plan = self.read(|c| {
            let removed = c.whitelist.iter().find(|e| e.uuid == uuid)?.name.clone();
            let next: Vec<_> = c
                .whitelist
                .iter()
                .filter(|e| e.uuid != uuid)
                .cloned()
                .collect();
            Some((c.whitelist_path.clone(), next, removed))
        });
        let Some((path, next, removed)) = plan else {
            return Ok(None);
        };
        save_whitelist_file(&path, &next)?;
        self.write(|c| c.whitelist = next);
        Ok(Some(removed))
    }

    /// Reloads `whitelist.json` from disk (problems are logged, as at start).
    pub fn whitelist_reload(&self) {
        let _turn = self.change_lock();
        let path = self.read(|c| c.whitelist_path.clone());
        let next = load_list(&path, parse_whitelist_entry);
        self.write(|c| c.whitelist = next);
    }

    /// Bans a player permanently and saves `banned-players.json`; returns
    /// `false` if the player is already actively banned.
    pub fn ban_add(
        &self,
        uuid: [u8; 16],
        name: &str,
        source: &str,
        reason: Option<String>,
    ) -> Result<bool, AccessError> {
        let now = Timestamp::now();
        let _turn = self.change_lock();
        let plan = self.read(|c| {
            if c.find_active_ban(&uuid, now).is_some() {
                return None;
            }
            // Expired entries for the same player give way to the new one.
            let mut next: Vec<BanEntry> =
                c.bans.iter().filter(|e| e.uuid != uuid).cloned().collect();
            next.push(BanEntry {
                uuid,
                name: name.to_owned(),
                created: now,
                source: source.to_owned(),
                expires: None,
                reason: reason.filter(|r| !r.is_empty() && r != DEFAULT_BAN_REASON),
            });
            Some((c.bans_path.clone(), next))
        });
        let Some((path, next)) = plan else {
            return Ok(false);
        };
        save_bans_file(&path, &next)?;
        self.write(|c| c.bans = next);
        Ok(true)
    }

    /// Removes every ban entry for `uuid`; returns the stored name if an
    /// active ban was among them.
    pub fn ban_remove(&self, uuid: [u8; 16]) -> Result<Option<String>, AccessError> {
        let now = Timestamp::now();
        let _turn = self.change_lock();
        let plan = self.read(|c| {
            let removed = c.find_active_ban(&uuid, now)?.name.clone();
            let next: Vec<_> = c.bans.iter().filter(|e| e.uuid != uuid).cloned().collect();
            Some((c.bans_path.clone(), next, removed))
        });
        let Some((path, next, removed)) = plan else {
            return Ok(None);
        };
        save_bans_file(&path, &next)?;
        self.write(|c| c.bans = next);
        Ok(Some(removed))
    }
}

impl AccessCheck for SharedAccess {
    fn check_login(&self, profile: &GameProfile) -> Option<String> {
        self.read(|access| access.check(profile))
            .map(|refusal| refusal.to_json())
    }
}

/// Reads a JSON array list file entry by entry; see [`AccessControl::load`].
fn load_list<T>(path: &Path, parse: fn(&Value) -> Result<T, &'static str>) -> Vec<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            log::event(
                "access_list_unreadable",
                &[("path", &path.display()), ("error", &error)],
            );
            return Vec::new();
        }
    };
    if text.trim().is_empty() {
        return Vec::new();
    }
    let entries = match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(entries)) => entries,
        Ok(_) => {
            log::event(
                "access_list_malformed",
                &[("path", &path.display()), ("error", &"not a JSON array")],
            );
            return Vec::new();
        }
        Err(error) => {
            log::event(
                "access_list_malformed",
                &[("path", &path.display()), ("error", &error)],
            );
            return Vec::new();
        }
    };
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| match parse(entry) {
            Ok(parsed) => Some(parsed),
            Err(problem) => {
                log::event(
                    "access_entry_skipped",
                    &[
                        ("path", &path.display()),
                        ("index", &index),
                        ("problem", &problem),
                    ],
                );
                None
            }
        })
        .collect()
}

/// The `uuid` and `name` every list entry needs.
fn parse_identity(entry: &Value) -> Result<([u8; 16], String), &'static str> {
    let uuid = entry
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or("no uuid")
        .and_then(|text| parse_uuid(text).ok_or("invalid uuid"))?;
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .ok_or("no name")?
        .to_owned();
    Ok((uuid, name))
}

fn parse_whitelist_entry(entry: &Value) -> Result<WhitelistEntry, &'static str> {
    let (uuid, name) = parse_identity(entry)?;
    Ok(WhitelistEntry { uuid, name })
}

/// A ban entry with vanilla's fallbacks: an unreadable `created` is now, a
/// missing or unreadable `expires` is permanent, a missing `source` is
/// `(Unknown)` and a missing `reason` is the default one.
fn parse_ban_entry(entry: &Value) -> Result<BanEntry, &'static str> {
    let (uuid, name) = parse_identity(entry)?;
    let text = |key| entry.get(key).and_then(Value::as_str);
    Ok(BanEntry {
        uuid,
        name,
        created: text("created")
            .and_then(parse_date)
            .unwrap_or_else(Timestamp::now),
        source: text("source").unwrap_or(UNKNOWN_SOURCE).to_owned(),
        expires: text("expires").and_then(parse_date),
        reason: text("reason")
            .filter(|r| !r.is_empty() && *r != DEFAULT_BAN_REASON)
            .map(str::to_owned),
    })
}

fn save_whitelist_file(path: &Path, entries: &[WhitelistEntry]) -> Result<(), AccessError> {
    let list: Vec<Value> = entries
        .iter()
        .map(|entry| json!({ "uuid": uuid_text(&entry.uuid), "name": entry.name }))
        .collect();
    write_list(path, &list)
}

fn save_bans_file(path: &Path, entries: &[BanEntry]) -> Result<(), AccessError> {
    let list: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let mut obj = Map::new();
            obj.insert("uuid".to_owned(), Value::String(uuid_text(&entry.uuid)));
            obj.insert("name".to_owned(), Value::String(entry.name.clone()));
            obj.insert(
                "created".to_owned(),
                Value::String(format_date(entry.created, FILE_DATE_FORMAT)),
            );
            obj.insert("source".to_owned(), Value::String(entry.source.clone()));
            let expires = entry.expires.map_or_else(
                || EXPIRES_FOREVER.to_owned(),
                |expires| format_date(expires, FILE_DATE_FORMAT),
            );
            obj.insert("expires".to_owned(), Value::String(expires));
            if let Some(reason) = &entry.reason {
                obj.insert("reason".to_owned(), Value::String(reason.clone()));
            }
            Value::Object(obj)
        })
        .collect();
    write_list(path, &list)
}

fn write_list(path: &Path, list: &[Value]) -> Result<(), AccessError> {
    let text = serde_json::to_string_pretty(list)
        .map_err(|e| AccessError::Malformed(path.to_path_buf(), e.to_string()))?;
    replace_atomically(path, &[text.as_bytes()]).map_err(|e| AccessError::Io(path.to_path_buf(), e))
}

/// A UUID in any form the `uuid` crate reads (hyphenated, simple, braced,
/// URN); anything else, including signs or non-ASCII text, is refused.
fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    uuid::Uuid::try_parse(text)
        .ok()
        .map(|uuid| *uuid.as_bytes())
}

/// Reads vanilla's `yyyy-MM-dd HH:mm:ss Z` (such as `2026-12-17 21:28:07 +0530`).
fn parse_date(text: &str) -> Option<Timestamp> {
    strtime::parse(FILE_DATE_FORMAT, text)
        .ok()?
        .to_timestamp()
        .ok()
}

/// Formats `at` in the server's time zone, as the official server does.
fn format_date(at: Timestamp, format: &str) -> String {
    strtime::format(format, &at.to_zoned_datetime(TimeZone::system())).unwrap_or_default()
}

#[cfg(test)]
mod tests;
