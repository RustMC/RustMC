//! The `server.properties` file: the settings server owners already know.
//!
//! Why: hosting panels and guides write this file, so RustMC reads it under
//! the same names and with the same defaults.
//! Done: the keys in [`DEFAULTS`]; a missing file or key is added with its
//! default, everything else in the file stays as it is, byte for byte.
//! Comments, both separators, the escapes of the format and values continued
//! on the next line.
//! TODO: the keys of features RustMC does not have yet are ignored.
//!
//! Sources: minecraft.wiki `Server.properties` (keys, defaults and ranges) and
//! `World seed` (words as seeds); the file the official 26.3 server writes;
//! the documentation of Java's `Properties.load` (the format).

use std::fmt::Display;
use std::fs;
use std::net::IpAddr;
use std::ops::{Range, RangeInclusive};
use std::path::Path;
use std::str::FromStr;

use crate::net::crypto::random_bytes;
use crate::server::access::ip_bans::DEFAULT_BANNED_IPS_FILE;
use crate::server::access::{DEFAULT_BANNED_PLAYERS_FILE, DEFAULT_WHITELIST_FILE};
use crate::server::config::{
    DEFAULT_OPS_FILE, MAX_MOTD_BYTES, MAX_PLAYERS, ServerConfig, VIEW_DISTANCE,
};
use crate::server::game::Difficulty;
use crate::server::join::GameMode;
use crate::storage::region_file::replace_atomically;

/// The keys RustMC uses, with the official defaults.
const DEFAULTS: [(&str, &str); 16] = [
    ("chat-spam-threshold-seconds", "10"),
    ("command-spam-threshold-seconds", "10"),
    ("difficulty", "easy"),
    ("enforce-secure-profile", "true"),
    ("enforce-whitelist", "false"),
    ("gamemode", "survival"),
    ("level-name", "world"),
    ("level-seed", ""),
    ("max-players", "20"),
    ("motd", "A Minecraft Server"),
    ("network-compression-threshold", "256"),
    ("online-mode", "true"),
    ("server-ip", ""),
    ("server-port", "25565"),
    ("view-distance", "10"),
    ("white-list", "false"),
];
const HEADER: &str = "# Minecraft server properties\n";

/// Keys and values in the order of the file.
pub type Properties = Vec<(String, String)>;

/// Splits a line at the first separator that is not escaped.
fn split(line: &str) -> (&str, &str) {
    let mut escaped = false;
    for (at, character) in line.char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '=' | ':' => return (&line[..at], &line[at + 1..]),
            _ => {}
        }
    }
    (line, "")
}

fn unescape(text: &str) -> String {
    let mut units: Vec<u16> = Vec::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        let plain = match character {
            '\\' => match characters.next() {
                Some('u') => {
                    let digits = characters.as_str().get(..4);
                    let unit = digits.and_then(|digits| u16::from_str_radix(digits, 16).ok());
                    if let Some(unit) = unit {
                        units.push(unit);
                        characters = characters.as_str()[4..].chars();
                    }
                    continue;
                }
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => other,
                None => continue,
            },
            other => other,
        };
        units.extend_from_slice(plain.encode_utf16(&mut [0; 2]));
    }
    String::from_utf16_lossy(&units)
}

/// One entry of the file: the bytes it takes up and its text, with the lines
/// it was continued on joined.
struct Entry {
    range: Range<usize>,
    text: String,
}

/// Finds the entries of a properties file. Blank lines and comments are left
/// out; a line that ends in an odd number of backslashes goes on in the next
/// one, whose leading space does not count.
fn entries(file: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut at = 0;
    let mut open: Option<(usize, Vec<u8>)> = None;
    for line in file.split_inclusive(|byte| *byte == b'\n') {
        let start = at;
        at += line.len();
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line).trim_ascii_start();
        if open.is_none() && (line.is_empty() || line.starts_with(b"#") || line.starts_with(b"!")) {
            continue;
        }
        let (start, mut text) = open.take().unwrap_or((start, Vec::new()));
        text.extend_from_slice(line);
        let backslashes = line.iter().rev().take_while(|byte| **byte == b'\\').count();
        if backslashes % 2 == 1 {
            text.pop();
            if at < file.len() {
                open = Some((start, text));
                continue;
            }
        }
        entries.push(Entry {
            range: start..at,
            // Older files may not be UTF-8; only the MOTD could suffer.
            text: String::from_utf8_lossy(&text).into_owned(),
        });
    }
    entries
}

/// Reads the bytes of a properties file.
pub fn parse(file: &[u8]) -> Properties {
    entries(file)
        .iter()
        .map(|entry| {
            let (key, value) = split(entry.text.trim());
            (unescape(key.trim()), unescape(value.trim()))
        })
        .collect()
}

/// Adds `key=value` as a line of its own at the end of a file.
fn push_line(file: &mut Vec<u8>, key: &str, value: &str) {
    if !file.is_empty() && !file.ends_with(b"\n") {
        file.push(b'\n');
    }
    file.extend_from_slice(format!("{key}={}\n", escape_value(value)).as_bytes());
}

/// The file's bytes, or the header a new file starts with.
fn read_or_new(path: &Path) -> std::io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HEADER.into()),
        read => read,
    }
}

/// Reads the file, adding what is missing from it.
pub fn load(path: &Path) -> Result<Properties, String> {
    let fail = |error: std::io::Error| format!("{}: {error}", path.display());
    let mut file = read_or_new(path).map_err(fail)?;
    let mut properties = parse(&file);
    let before = properties.len();
    for (key, value) in DEFAULTS {
        if properties.iter().all(|(known, _)| known != key) {
            push_line(&mut file, key, value);
            properties.push((key.to_owned(), value.to_owned()));
        }
    }
    if properties.len() > before {
        replace_atomically(path, &[&file]).map_err(fail)?;
    }
    Ok(properties)
}

/// Escapes `text` as Java's `Properties.store` writes a value.
fn escape_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, character) in text.chars().enumerate() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{c}' => out.push_str("\\f"),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(character);
            }
            ' ' if at == 0 => out.push_str("\\ "),
            other => out.push(other),
        }
    }
    out
}

/// Sets `key` to `value` in the file, keeping every other byte as it is, and
/// replaces the file atomically. A key that is missing is added.
pub fn set_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("{}: {error}", path.display());
    let file = read_or_new(path).map_err(fail)?;
    let mut out = Vec::with_capacity(file.len() + key.len() + value.len() + 2);
    let mut copied = 0;
    for entry in entries(&file) {
        if unescape(split(entry.text.trim()).0.trim()) == key {
            // Every repeat is rewritten, so whichever Java reads is right.
            out.extend_from_slice(&file[copied..entry.range.start]);
            push_line(&mut out, key, value);
            copied = entry.range.end;
        }
    }
    out.extend_from_slice(&file[copied..]);
    if copied == 0 {
        push_line(&mut out, key, value);
    }
    replace_atomically(path, &[&out]).map_err(fail)
}

/// The last value of a key, as Java reads repeated ones.
pub fn value<'a>(properties: &'a Properties, key: &str) -> &'a str {
    properties
        .iter()
        .rev()
        .find(|(known, _)| known == key)
        .map_or("", |(_, value)| value)
}

fn number<T: FromStr + PartialOrd + Display>(
    properties: &Properties,
    key: &str,
    range: &RangeInclusive<T>,
) -> Result<T, String> {
    value(properties, key)
        .parse()
        .ok()
        .filter(|number| range.contains(number))
        .ok_or_else(|| {
            let (from, to) = (range.start(), range.end());
            format!("{key} must be a number from {from} to {to}")
        })
}

/// A seed as the official server reads it: a number, any other text by its
/// Java hash, and nothing for a random one.
fn seed(text: &str) -> Result<i64, String> {
    if text.is_empty() {
        let mut bytes = [0; 8];
        random_bytes(&mut bytes).map_err(|_| "no random numbers available".to_owned())?;
        return Ok(i64::from_be_bytes(bytes));
    }
    Ok(text.parse().unwrap_or_else(|_| {
        i64::from(text.encode_utf16().fold(0i32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(i32::from(unit))
        }))
    }))
}

/// Puts the settings into `config`, with files below `folder`.
pub fn apply(
    properties: &Properties,
    folder: &Path,
    mut config: ServerConfig,
) -> Result<ServerConfig, String> {
    let get = |key| value(properties, key);
    let ip = get("server-ip");
    if !ip.is_empty() {
        let ip: IpAddr = ip
            .parse()
            .map_err(|_| "server-ip must be an IP address, or empty for all".to_owned())?;
        config.address.set_ip(ip);
    }
    config
        .address
        .set_port(number(properties, "server-port", &(0..=u16::MAX))?);
    config.online_mode = get("online-mode")
        .to_ascii_lowercase()
        .parse()
        .map_err(|_| "online-mode must be true or false".to_owned())?;
    config.max_players = number(properties, "max-players", &MAX_PLAYERS)?;
    config.view_distance = number(properties, "view-distance", &VIEW_DISTANCE)?;
    let threshold: i32 = number(
        properties,
        "network-compression-threshold",
        &(-1..=i32::MAX),
    )?;
    config.compression_threshold = usize::try_from(threshold).ok();
    config.game_mode = GameMode::from_name(get("gamemode"))
        .ok_or_else(|| "gamemode must be survival, creative, adventure or spectator".to_owned())?;
    config.difficulty = Difficulty::parse(get("difficulty"))
        .ok_or_else(|| "difficulty must be peaceful, easy, normal or hard".to_owned())?;
    if get("motd").len() > MAX_MOTD_BYTES {
        return Err(format!("motd must be at most {MAX_MOTD_BYTES} bytes"));
    }
    get("motd").clone_into(&mut config.motd);
    if get("level-name").is_empty() {
        return Err("level-name must not be empty".to_owned());
    }
    config.world_dir = folder.join(get("level-name"));
    config.ops_file = folder.join(DEFAULT_OPS_FILE);
    config.whitelist_file = folder.join(DEFAULT_WHITELIST_FILE);
    config.banned_players_file = folder.join(DEFAULT_BANNED_PLAYERS_FILE);
    config.banned_ips_file = folder.join(DEFAULT_BANNED_IPS_FILE);
    config.properties_file = Some(folder.join(super::PROPERTIES_FILE));
    config.whitelist = get("white-list")
        .to_ascii_lowercase()
        .parse()
        .map_err(|_| "white-list must be true or false".to_owned())?;
    config.enforce_whitelist = get("enforce-whitelist")
        .to_ascii_lowercase()
        .parse()
        .map_err(|_| "enforce-whitelist must be true or false".to_owned())?;
    config.enforce_secure_profile = get("enforce-secure-profile")
        .to_ascii_lowercase()
        .parse()
        .map_err(|_| "enforce-secure-profile must be true or false".to_owned())?;
    let any = i32::MIN..=i32::MAX;
    config.chat_spam_threshold_seconds = number(properties, "chat-spam-threshold-seconds", &any)?;
    config.command_spam_threshold_seconds =
        number(properties, "command-spam-threshold-seconds", &any)?;
    config.seed = seed(get("level-seed"))?;
    Ok(config)
}
