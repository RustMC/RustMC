//! Server access control: `whitelist.json` and `banned-players.json`.
//!
//! Why: server operators need to restrict joins to approved players, keep
//! banned players out across restarts, and interoperate with vanilla's JSON
//! files so lists carry over without re-entry.
//! Done: loading, reloading, and atomically writing `whitelist.json` and
//! `banned-players.json` in vanilla's JSON format; ban expiry parsing; exact
//! 26.3 translate-component login disconnect messages; operator whitelist
//! bypass; thread-safe sharing between login threads and the game loop.
//! Not done: IP bans (`banned-ips.json`) and online-mode Mojang profile lookup
//! for offline players by name alone.
//!
//! Sources: `whitelist.json`, `banned-players.json`, login disconnect JSON
//! payloads, op whitelist bypass, and command replies measured directly on the
//! official Java 26.3 server (docs/PROVENANCE.md); Howard Hinnant's civil
//! calendar algorithm for UTC date formatting/parsing.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::net::identity::{GameProfile, uuid_text};
use crate::net::login::AccessCheck;
use crate::storage::region_file::replace_atomically;

/// Vanilla's default whitelist file name.
pub const DEFAULT_WHITELIST_FILE: &str = "whitelist.json";
/// Vanilla's default player-ban file name.
pub const DEFAULT_BANNED_PLAYERS_FILE: &str = "banned-players.json";
/// Vanilla's default ban reason when none is given.
pub const DEFAULT_BAN_REASON: &str = "Banned by an operator.";
/// Vanilla's sentinel expiry string for permanent bans.
pub const EXPIRES_FOREVER: &str = "forever";

/// Seconds per calendar day.
const SECS_PER_DAY: i64 = 86_400;
/// Offset between 1970-01-01 and 0000-03-01 in days (civil calendar epoch).
const CIVIL_EPOCH_DAYS: i64 = 719_468;
/// Days in a 400-year Gregorian era.
const DAYS_PER_ERA: i64 = 146_097;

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
    pub created: String,
    pub source: String,
    pub expires: String,
    /// `None` corresponds to vanilla's default reason (`DEFAULT_BAN_REASON`).
    pub reason: Option<String>,
}

impl BanEntry {
    /// Human-readable ban reason, falling back to vanilla's default.
    pub fn display_reason(&self) -> &str {
        self.reason
            .as_deref()
            .filter(|r| !r.is_empty())
            .unwrap_or(DEFAULT_BAN_REASON)
    }

    /// Whether this ban is expired at `now_unix` seconds since Unix epoch.
    pub fn is_expired(&self, now_unix: i64) -> bool {
        if self.expires.eq_ignore_ascii_case(EXPIRES_FOREVER) {
            return false;
        }
        parse_timestamp_utc(&self.expires).is_some_and(|exp| now_unix >= exp)
    }
}

/// Why an access-control file could not be loaded or saved.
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
    /// Loads `whitelist.json` and `banned-players.json`; missing files start
    /// empty.
    pub fn load(
        whitelist_path: &Path,
        bans_path: &Path,
        whitelist_enabled: bool,
        enforce_whitelist: bool,
        op_uuids: impl IntoIterator<Item = [u8; 16]>,
    ) -> Result<Self, AccessError> {
        let whitelist = load_whitelist_file(whitelist_path)?;
        let bans = load_bans_file(bans_path)?;
        Ok(Self {
            whitelist_enabled,
            enforce_whitelist,
            whitelist_path: whitelist_path.to_path_buf(),
            whitelist,
            bans_path: bans_path.to_path_buf(),
            bans,
            op_uuids: op_uuids.into_iter().collect(),
        })
    }

    /// Checks whether `profile` may log in; returns the exact 26.3 JSON text
    /// component for `login_disconnect` if refused.
    pub fn check_login(&self, profile: &GameProfile) -> Option<String> {
        let now = unix_now();
        if let Some(ban) = self.find_active_ban(&profile.uuid, &profile.name, now) {
            return Some(ban_disconnect_json(ban.reason.as_deref()));
        }
        if self.whitelist_enabled && !self.is_whitelisted_or_op(&profile.uuid, &profile.name) {
            return Some(not_whitelisted_disconnect_json());
        }
        None
    }

    /// Whether a player is allowed to stay online when `enforce_whitelist` is
    /// enabled.
    pub fn is_whitelisted_or_op(&self, uuid: &[u8; 16], name: &str) -> bool {
        self.op_uuids.contains(uuid)
            || self
                .whitelist
                .iter()
                .any(|e| e.uuid == *uuid || e.name.eq_ignore_ascii_case(name))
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

    /// Sorted names currently on the whitelist.
    pub fn whitelist_names(&self) -> Vec<String> {
        self.whitelist.iter().map(|e| e.name.clone()).collect()
    }

    /// Adds a player to `whitelist.json`; returns `false` if already present.
    pub fn whitelist_add(&mut self, uuid: [u8; 16], name: &str) -> Result<bool, AccessError> {
        if self
            .whitelist
            .iter()
            .any(|e| e.uuid == uuid || e.name.eq_ignore_ascii_case(name))
        {
            return Ok(false);
        }
        let mut next = self.whitelist.clone();
        next.push(WhitelistEntry {
            uuid,
            name: name.to_owned(),
        });
        save_whitelist_file(&self.whitelist_path, &next)?;
        self.whitelist = next;
        Ok(true)
    }

    /// Removes a player from `whitelist.json` by UUID or case-insensitive name.
    /// Returns the removed player's stored name when found.
    pub fn whitelist_remove(
        &mut self,
        uuid: Option<[u8; 16]>,
        name: &str,
    ) -> Result<Option<String>, AccessError> {
        let idx = self
            .whitelist
            .iter()
            .position(|e| uuid.is_some_and(|u| e.uuid == u) || e.name.eq_ignore_ascii_case(name));
        let Some(idx) = idx else {
            return Ok(None);
        };
        let mut next = self.whitelist.clone();
        let removed = next.remove(idx);
        save_whitelist_file(&self.whitelist_path, &next)?;
        self.whitelist = next;
        Ok(Some(removed.name))
    }

    /// Reloads `whitelist.json` from disk.
    pub fn whitelist_reload(&mut self) -> Result<(), AccessError> {
        self.whitelist = load_whitelist_file(&self.whitelist_path)?;
        Ok(())
    }

    /// Active (non-expired) player bans.
    pub fn active_bans(&self) -> Vec<BanEntry> {
        let now = unix_now();
        self.bans
            .iter()
            .filter(|b| !b.is_expired(now))
            .cloned()
            .collect()
    }

    /// Bans a player and saves `banned-players.json`; returns `false` if
    /// already actively banned.
    pub fn ban_add(
        &mut self,
        uuid: [u8; 16],
        name: &str,
        source: &str,
        reason: Option<String>,
    ) -> Result<bool, AccessError> {
        let now = unix_now();
        if self.find_active_ban(&uuid, name, now).is_some() {
            return Ok(false);
        }
        // Drop any expired entry for the same player before inserting.
        let mut next: Vec<BanEntry> = self
            .bans
            .iter()
            .filter(|e| e.uuid != uuid && !e.name.eq_ignore_ascii_case(name))
            .cloned()
            .collect();
        let clean_reason = reason.filter(|r| !r.is_empty() && r != DEFAULT_BAN_REASON);
        next.push(BanEntry {
            uuid,
            name: name.to_owned(),
            created: format_utc(now),
            source: source.to_owned(),
            expires: EXPIRES_FOREVER.to_owned(),
            reason: clean_reason,
        });
        save_bans_file(&self.bans_path, &next)?;
        self.bans = next;
        Ok(true)
    }

    /// Pardons a player from `banned-players.json`; returns the stored player
    /// name if an active ban was removed.
    pub fn ban_remove(
        &mut self,
        uuid: Option<[u8; 16]>,
        name: &str,
    ) -> Result<Option<String>, AccessError> {
        let now = unix_now();
        let idx = self.bans.iter().position(|e| {
            !e.is_expired(now)
                && (uuid.is_some_and(|u| e.uuid == u) || e.name.eq_ignore_ascii_case(name))
        });
        let Some(idx) = idx else {
            return Ok(None);
        };
        let mut next = self.bans.clone();
        let removed = next.remove(idx);
        save_bans_file(&self.bans_path, &next)?;
        self.bans = next;
        Ok(Some(removed.name))
    }

    /// Keeps operator whitelist-bypass state aligned with `ops.json`.
    pub fn sync_op(&mut self, uuid: [u8; 16], is_op: bool) {
        if is_op {
            self.op_uuids.insert(uuid);
        } else {
            self.op_uuids.remove(&uuid);
        }
    }

    fn find_active_ban(&self, uuid: &[u8; 16], name: &str, now: i64) -> Option<&BanEntry> {
        self.bans
            .iter()
            .find(|e| !e.is_expired(now) && (e.uuid == *uuid || e.name.eq_ignore_ascii_case(name)))
    }
}

/// Shared handle used by both login threads (`AccessCheck`) and the game loop.
#[derive(Debug, Clone)]
pub struct SharedAccess(Arc<RwLock<AccessControl>>);

impl SharedAccess {
    pub fn new(control: AccessControl) -> Self {
        Self(Arc::new(RwLock::new(control)))
    }

    pub fn read<R>(&self, f: impl FnOnce(&AccessControl) -> R) -> R {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn write<R>(&self, f: impl FnOnce(&mut AccessControl) -> R) -> R {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }
}

impl AccessCheck for SharedAccess {
    fn check_login(&self, profile: &GameProfile) -> Option<String> {
        self.read(|access| access.check_login(profile))
    }
}

/// Exact Official 26.3 JSON text component sent when a player is not whitelisted.
pub fn not_whitelisted_disconnect_json() -> String {
    json!({ "translate": "multiplayer.disconnect.not_whitelisted" }).to_string()
}

/// Exact Official 26.3 JSON text component sent when a player is banned.
pub fn ban_disconnect_json(reason: Option<&str>) -> String {
    match reason.filter(|r| !r.is_empty() && *r != DEFAULT_BAN_REASON) {
        Some(custom) => json!({
            "translate": "multiplayer.disconnect.banned.reason",
            "with": [custom],
        })
        .to_string(),
        None => json!({
            "translate": "multiplayer.disconnect.banned.reason",
            "with": [{ "translate": "multiplayer.disconnect.banned.reason.default" }],
        })
        .to_string(),
    }
}

fn load_whitelist_file(path: &Path) -> Result<Vec<WhitelistEntry>, AccessError> {
    let text = read_optional(path)?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    parse_whitelist(&text).map_err(|what| AccessError::Malformed(path.to_path_buf(), what))
}

fn save_whitelist_file(path: &Path, entries: &[WhitelistEntry]) -> Result<(), AccessError> {
    let list: Vec<Value> = entries
        .iter()
        .map(|entry| {
            json!({
                "uuid": uuid_text(&entry.uuid),
                "name": entry.name,
            })
        })
        .collect();
    let text = serde_json::to_string_pretty(&list)
        .map_err(|e| AccessError::Malformed(path.to_path_buf(), e.to_string()))?;
    replace_atomically(path, &[text.as_bytes()]).map_err(|e| AccessError::Io(path.to_path_buf(), e))
}

fn load_bans_file(path: &Path) -> Result<Vec<BanEntry>, AccessError> {
    let text = read_optional(path)?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    parse_bans(&text).map_err(|what| AccessError::Malformed(path.to_path_buf(), what))
}

fn save_bans_file(path: &Path, entries: &[BanEntry]) -> Result<(), AccessError> {
    let list: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let mut obj = Map::new();
            obj.insert("uuid".to_owned(), Value::String(uuid_text(&entry.uuid)));
            obj.insert("name".to_owned(), Value::String(entry.name.clone()));
            obj.insert("created".to_owned(), Value::String(entry.created.clone()));
            obj.insert("source".to_owned(), Value::String(entry.source.clone()));
            obj.insert("expires".to_owned(), Value::String(entry.expires.clone()));
            if let Some(reason) = &entry.reason {
                obj.insert("reason".to_owned(), Value::String(reason.clone()));
            }
            Value::Object(obj)
        })
        .collect();
    let text = serde_json::to_string_pretty(&list)
        .map_err(|e| AccessError::Malformed(path.to_path_buf(), e.to_string()))?;
    replace_atomically(path, &[text.as_bytes()]).map_err(|e| AccessError::Io(path.to_path_buf(), e))
}

fn read_optional(path: &Path) -> Result<String, AccessError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(AccessError::Io(path.to_path_buf(), error)),
    }
}

fn parse_whitelist(text: &str) -> Result<Vec<WhitelistEntry>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let entries = value.as_array().ok_or("not a JSON array")?;
    entries
        .iter()
        .map(|entry| {
            let uuid = entry
                .get("uuid")
                .and_then(Value::as_str)
                .and_then(parse_uuid)
                .ok_or("an entry has no valid uuid")?;
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .ok_or("an entry has no name")?
                .to_owned();
            Ok(WhitelistEntry { uuid, name })
        })
        .collect()
}

fn parse_bans(text: &str) -> Result<Vec<BanEntry>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let entries = value.as_array().ok_or("not a JSON array")?;
    entries
        .iter()
        .map(|entry| {
            let uuid = entry
                .get("uuid")
                .and_then(Value::as_str)
                .and_then(parse_uuid)
                .ok_or("an entry has no valid uuid")?;
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .ok_or("an entry has no name")?
                .to_owned();
            let created = entry
                .get("created")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let source = entry
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("Server")
                .to_owned();
            let expires = entry
                .get("expires")
                .and_then(Value::as_str)
                .unwrap_or(EXPIRES_FOREVER)
                .to_owned();
            let reason = entry
                .get("reason")
                .and_then(Value::as_str)
                .filter(|r| !r.is_empty() && *r != DEFAULT_BAN_REASON)
                .map(str::to_owned);
            Ok(BanEntry {
                uuid,
                name,
                created,
                source,
                expires,
                reason,
            })
        })
        .collect()
}

fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Formats a Unix timestamp as vanilla's `YYYY-MM-DD HH:MM:SS +0000`.
fn format_utc(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(SECS_PER_DAY);
    let secs = unix_secs.rem_euclid(SECS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    let second = secs % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} +0000")
}

/// Parses vanilla's `YYYY-MM-DD HH:MM:SS +HHMM` / `-HHMM` timestamp to UTC Unix seconds.
fn parse_timestamp_utc(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let date: Vec<i64> = parts[0]
        .split('-')
        .map(|s| s.parse().ok())
        .collect::<Option<_>>()?;
    let time: Vec<i64> = parts[1]
        .split(':')
        .map(|s| s.parse().ok())
        .collect::<Option<_>>()?;
    if date.len() != 3 || time.len() != 3 {
        return None;
    }
    let tz = parts[2];
    if tz.len() != 5 {
        return None;
    }
    let sign: i64 = match tz.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let tz_h: i64 = tz[1..3].parse().ok()?;
    let tz_m: i64 = tz[3..5].parse().ok()?;
    let offset_secs = sign * (tz_h * 3600 + tz_m * 60);
    let days = days_from_civil(date[0], date[1] as u32, date[2] as u32);
    Some(days * SECS_PER_DAY + time[0] * 3600 + time[1] * 60 + time[2] - offset_secs)
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + CIVIL_EPOCH_DAYS;
    let era = z.div_euclid(DAYS_PER_ERA);
    let doe = (z - era * DAYS_PER_ERA) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Howard Hinnant's days-from-civil algorithm (inverse of `civil_from_days`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * DAYS_PER_ERA + doe as i64 - CIVIL_EPOCH_DAYS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::identity::offline_uuid;

    fn temp_dir(tag: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        dir.push(format!("rustmc-access-{tag}-{pid}-{nanos}"));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[test]
    fn utc_calendar_roundtrips_vanilla_timestamps() {
        let ts = "2026-12-17 21:28:07 +0530";
        let unix = parse_timestamp_utc(ts).expect("parse");
        assert_eq!(format_utc(unix), "2026-12-17 15:58:07 +0000");
        assert_eq!(parse_timestamp_utc("1970-01-01 00:00:00 +0000"), Some(0));
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 +0000");
    }

    #[test]
    fn whitelist_and_bans_persist_in_official_26_3_json_format() {
        let dir = temp_dir("persist");
        let wl = dir.join("whitelist.json");
        let bans = dir.join("banned-players.json");
        let op = GameProfile::offline("OpUser");
        let guest = GameProfile::offline("Guest");
        let griefer = GameProfile::offline("Griefer");

        let mut access = AccessControl::load(&wl, &bans, true, false, [op.uuid]).expect("load");
        // Op bypasses whitelist, guest is blocked with exact 26.3 JSON.
        assert_eq!(access.check_login(&op), None);
        assert_eq!(
            access.check_login(&guest),
            Some(r#"{"translate":"multiplayer.disconnect.not_whitelisted"}"#.to_owned())
        );

        assert!(access.whitelist_add(guest.uuid, &guest.name).expect("add"));
        assert!(!access.whitelist_add(guest.uuid, &guest.name).expect("dup"));
        assert_eq!(access.check_login(&guest), None);

        assert!(
            access
                .ban_add(
                    griefer.uuid,
                    &griefer.name,
                    "Server",
                    Some("griefing".to_owned())
                )
                .expect("ban")
        );
        assert!(
            !access
                .ban_add(griefer.uuid, &griefer.name, "Server", None)
                .expect("dup ban")
        );
        assert_eq!(
            access.check_login(&griefer),
            Some(
                r#"{"translate":"multiplayer.disconnect.banned.reason","with":["griefing"]}"#
                    .to_owned()
            )
        );

        // Reload from disk and confirm JSON compatibility.
        let reloaded = AccessControl::load(&wl, &bans, true, false, [op.uuid]).expect("reload");
        assert_eq!(reloaded.check_login(&guest), None);
        assert_eq!(reloaded.check_login(&griefer), access.check_login(&griefer));

        // Verify expired ban does not block login.
        std::fs::write(
            &bans,
            format!(
                r#"[{{"uuid":"{}","name":"Expired","created":"2020-01-01 00:00:00 +0000","source":"Server","expires":"2020-01-02 00:00:00 +0000"}}]"#,
                uuid_text(&offline_uuid("Expired"))
            ),
        )
        .expect("write expired");
        let expired = AccessControl::load(&wl, &bans, false, false, []).expect("load expired");
        assert_eq!(expired.check_login(&GameProfile::offline("Expired")), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
