//! Server access control: `whitelist.json`, `banned-players.json` and
//! `banned-ips.json`.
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
//! Bans of addresses are in `ip_bans`.
//!
//! Sources: `whitelist.json`, `banned-players.json`, login disconnect JSON
//! payloads, op whitelist bypass, and command replies measured directly on the
//! official Java 26.3 server (docs/PROVENANCE.md). Dates use the `jiff` crate.

use std::collections::HashSet;
use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use jiff::Timestamp;
use jiff::fmt::strtime;
use jiff::tz::TimeZone;
use serde_json::{Map, Value, json};

use crate::java_wire::{WireError, put_nbt_string_payload};
use crate::net::identity::{GameProfile, parse_uuid, uuid_text};
use crate::net::login::AccessCheck;
use crate::server::log;
use crate::storage::region_file::replace_atomically;

pub mod ip_bans;

use ip_bans::IpBanEntry;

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
/// Layout of the expiry in the ban message, without the time zone.
const MESSAGE_DATE_FORMAT: &str = "%Y-%m-%d at %H:%M:%S";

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
    pub terms: Terms,
}

/// Who banned somebody, why and for how long; the same for players and
/// addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    pub created: Timestamp,
    pub source: String,
    /// `None` is a permanent ban (`"forever"`).
    pub expires: Option<Timestamp>,
    /// `None` corresponds to vanilla's default reason (`DEFAULT_BAN_REASON`).
    pub reason: Option<String>,
}

impl Terms {
    /// A ban by `source` that starts now and does not end.
    fn forever(now: Timestamp, source: &str, reason: Option<String>) -> Self {
        Self {
            created: now,
            source: source.to_owned(),
            expires: None,
            reason: reason.filter(|r| !r.is_empty() && r != DEFAULT_BAN_REASON),
        }
    }

    /// Reads them with vanilla's fallbacks: an unreadable `created` is now, a
    /// missing or unreadable `expires` is permanent, a missing `source` is
    /// `(Unknown)` and a missing `reason` is the default one.
    fn parse(entry: &Value) -> Self {
        let text = |key| entry.get(key).and_then(Value::as_str);
        Self {
            created: text("created")
                .and_then(parse_date)
                .unwrap_or_else(Timestamp::now),
            source: text("source").unwrap_or(UNKNOWN_SOURCE).to_owned(),
            expires: text("expires").and_then(parse_date),
            reason: text("reason")
                .filter(|r| !r.is_empty() && *r != DEFAULT_BAN_REASON)
                .map(str::to_owned),
        }
    }

    /// Adds them to an entry of a file.
    fn write(&self, object: &mut Map<String, Value>) {
        let mut put = |key: &str, text: String| object.insert(key.to_owned(), Value::String(text));
        put("created", format_date(self.created, FILE_DATE_FORMAT));
        put("source", self.source.clone());
        let expires = self.expires.map_or_else(
            || EXPIRES_FOREVER.to_owned(),
            |expires| format_date(expires, FILE_DATE_FORMAT),
        );
        put("expires", expires);
        if let Some(reason) = &self.reason {
            put("reason", reason.clone());
        }
    }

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
    Banned(Terms),
    BannedIp(Terms),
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
            Self::Banned(terms) => ban_message(
                terms,
                "multiplayer.disconnect.banned.reason",
                "multiplayer.disconnect.banned.expiration",
            ),
            Self::BannedIp(terms) => ban_message(
                terms,
                "multiplayer.disconnect.banned_ip.reason",
                "multiplayer.disconnect.banned_ip.expiration",
            ),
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

/// The reason of a ban and, if it ends, when.
fn ban_message(terms: &Terms, key: &'static str, end_key: &'static str) -> Text {
    let reason = match &terms.reason {
        Some(custom) => Text::Literal(custom.clone()),
        None => Text::Translate {
            key: "multiplayer.disconnect.banned.reason.default",
            with: Vec::new(),
            extra: Vec::new(),
        },
    };
    let end = terms.expires.map(|expires| Text::Translate {
        key: end_key,
        with: vec![Text::Literal(message_date(expires, &TimeZone::system()))],
        extra: Vec::new(),
    });
    Text::Translate {
        key,
        with: vec![reason],
        extra: end.into_iter().collect(),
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

/// In-memory whitelist, ban lists, and operator-bypass set backed by vanilla's
/// `whitelist.json`, `banned-players.json` and `banned-ips.json`.
#[derive(Debug)]
pub struct AccessControl {
    whitelist_enabled: bool,
    enforce_whitelist: bool,
    whitelist_path: PathBuf,
    whitelist: Vec<WhitelistEntry>,
    bans_path: PathBuf,
    bans: Vec<BanEntry>,
    ip_bans_path: PathBuf,
    ip_bans: Vec<IpBanEntry>,
    op_uuids: HashSet<[u8; 16]>,
}

impl AccessControl {
    /// Loads the whitelist and the bans of players and addresses. A missing
    /// file starts empty; an unreadable or malformed one is logged and starts empty, and
    /// a malformed entry is logged and skipped, as on the official server.
    pub fn load(
        whitelist_path: &Path,
        bans_path: &Path,
        ip_bans_path: &Path,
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
            ip_bans_path: ip_bans_path.to_path_buf(),
            ip_bans: load_list(ip_bans_path, ip_bans::parse_entry),
            op_uuids: op_uuids.into_iter().collect(),
        }
    }

    /// Whether `profile` may join from `address`, and if not, why. Checked in
    /// the order of the official server; operators pass the whitelist only.
    pub fn check(&self, profile: &GameProfile, address: IpAddr) -> Option<Refusal> {
        let now = Timestamp::now();
        if let Some(ban) = self.find_active_ban(&profile.uuid, now) {
            return Some(Refusal::Banned(ban.terms.clone()));
        }
        if self.whitelist_enabled && !self.is_whitelisted_or_op(&profile.uuid) {
            return Some(Refusal::NotWhitelisted);
        }
        self.find_active_ip_ban(address, now)
            .map(|ban| Refusal::BannedIp(ban.terms.clone()))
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
            .filter(|b| !b.terms.is_expired(now))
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
            .find(|e| e.uuid == *uuid && !e.terms.is_expired(now))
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
                terms: Terms::forever(now, source, reason),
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
    fn check_login(&self, profile: &GameProfile, address: IpAddr) -> Option<String> {
        self.read(|access| access.check(profile, address))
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

fn parse_ban_entry(entry: &Value) -> Result<BanEntry, &'static str> {
    let (uuid, name) = parse_identity(entry)?;
    let terms = Terms::parse(entry);
    Ok(BanEntry { uuid, name, terms })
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
            entry.terms.write(&mut obj);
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

/// The end of a ban as the official server shows it, such as `2027-01-05 at
/// 10:00:00 GMT+05:30`; two zones go by a name of their own.
fn message_date(at: Timestamp, zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(zone.clone());
    let format = match at.strftime("%Z").to_string().as_str() {
        "UTC" => format!("{MESSAGE_DATE_FORMAT} UTC"),
        _ if at.offset().is_zero() => format!("{MESSAGE_DATE_FORMAT} GMT"),
        _ => format!("{MESSAGE_DATE_FORMAT} GMT%:z"),
    };
    strtime::format(format, &at).unwrap_or_default()
}

#[cfg(test)]
mod tests;
