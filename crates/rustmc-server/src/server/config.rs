//! The `[server]` configuration table of the playable server.
//!
//! Why: running a shared world needs its own settings (address, online mode,
//! player limit, MOTD, compression, view distance) and connection limits.
//! Done: parsing with defaults and named bounds; key names follow vanilla's
//! `server.properties` (`online-mode` becomes `online_mode`). A literal
//! `server.properties` is read by `launch`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::ops::RangeInclusive;
use std::path::PathBuf;

use super::access::ip_bans::DEFAULT_BANNED_IPS_FILE;
use super::access::{DEFAULT_BANNED_PLAYERS_FILE, DEFAULT_WHITELIST_FILE};
use super::game::Difficulty;
use super::join::GameMode;
use crate::java_wire::MAX_PACKET_WIRE_BYTES;
use crate::net::session_server::{MOJANG_PROFILE_SERVER, MOJANG_SESSION_SERVER};

/// Vanilla's default `server-port`.
pub const DEFAULT_PORT: u16 = 25565;
/// Vanilla's default `max-players`.
pub const DEFAULT_MAX_PLAYERS: usize = 20;
/// The official limit for chat and for commands.
const DEFAULT_SPAM_THRESHOLD_SECONDS: i32 = 10;
/// Vanilla's default `network-compression-threshold`.
pub const DEFAULT_COMPRESSION_THRESHOLD: usize = 256;
/// Vanilla's default `view-distance`.
pub const DEFAULT_VIEW_DISTANCE: u8 = 10;
/// Vanilla's default `motd`.
pub const DEFAULT_MOTD: &str = "A Minecraft Server";
/// Default `read_bytes_per_second`: far above what a playing client sends,
/// low enough that one connection cannot monopolise a reader thread.
pub const DEFAULT_READ_BYTES_PER_SECOND: usize = 1_048_576;
/// Default `login_timeout_ms`, generous for a session-server round trip.
pub const DEFAULT_LOGIN_TIMEOUT_MS: u64 = 30_000;
/// Default `outbound_queue_packets`: room for a full view-distance chunk
/// burst plus entity updates.
pub const DEFAULT_OUTBOUND_QUEUE_PACKETS: usize = 4_096;

/// Allowed `max_players`: each player owns bounded queues and a reader and
/// writer thread, so this caps memory and threads.
pub const MAX_PLAYERS: RangeInclusive<usize> = 1..=1_000;
/// Allowed `view_distance` in chunks, the client's own range.
pub const VIEW_DISTANCE: RangeInclusive<u8> = 2..=32;
/// Allowed `max_packet_bytes` (one serverbound packet after decompression).
pub const MAX_PACKET_BYTES: RangeInclusive<usize> = 1_024..=MAX_PACKET_WIRE_BYTES;
/// Allowed `read_bytes_per_second` per connection.
pub const READ_BYTES_PER_SECOND: RangeInclusive<usize> = 4_096..=16_777_216;
/// Allowed `login_timeout_ms`: how long a connection may take from first
/// byte to joining the world.
pub const LOGIN_TIMEOUT_MS: RangeInclusive<u64> = 1_000..=120_000;
/// Allowed `outbound_queue_packets`: packets waiting for one slow client
/// before it is disconnected.
pub const OUTBOUND_QUEUE_PACKETS: RangeInclusive<usize> = 64..=65_536;
/// Allowed `autosave_interval_seconds`. Vanilla saves every 6,000 ticks
/// (five minutes); edits in between are kept safe by the journal.
pub const AUTOSAVE_INTERVAL_SECONDS: RangeInclusive<u64> = 10..=3_600;
/// Default `autosave_interval_seconds`, vanilla's five minutes.
pub const DEFAULT_AUTOSAVE_INTERVAL_SECONDS: u64 = 300;
/// Default `world_dir`, relative to the working directory.
pub const DEFAULT_WORLD_DIR: &str = "world";
/// Default `ops_file`, vanilla's operator list, relative to the working
/// directory.
pub const DEFAULT_OPS_FILE: &str = "ops.json";
/// Where the per-item component reports sit relative to the directory of
/// `registries.json` in the official data-generator output.
pub const ITEM_COMPONENTS_BESIDE_REPORT: &str = "minecraft/components/item";
/// Where the data generator's `data` output (loot tables, predicates, tags)
/// sits relative to the directory of `registries.json`.
pub const DATA_BESIDE_REPORTS: &str = "../data";

/// Allowed `generation_workers`: chunk generation threads.
pub const GENERATION_WORKERS: RangeInclusive<usize> = 1..=64;

/// Longest MOTD accepted, in bytes.
pub const MAX_MOTD_BYTES: usize = 256;

/// Settings of the playable server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub address: SocketAddr,
    pub online_mode: bool,
    pub max_players: usize,
    pub motd: String,
    /// `None` disables compression (vanilla's `-1`).
    pub compression_threshold: Option<usize>,
    pub view_distance: u8,
    pub game_mode: GameMode,
    pub difficulty: Difficulty,
    /// Operator-provisioned identifier manifest of the 26.3 registries.
    pub registry_manifest: PathBuf,
    /// Operator-provisioned 26.3 block-state and biome id table.
    pub registry_table: PathBuf,
    /// The official 26.3 `reports/registries.json` (item and entity ids).
    pub registries_report: PathBuf,
    /// The official per-item component reports (stack sizes).
    pub item_components: PathBuf,
    /// The official data directory holding `minecraft/loot_table`; without
    /// it, broken blocks drop nothing.
    pub loot_data: PathBuf,
    /// The operator list, in vanilla's `ops.json` format.
    pub ops_file: PathBuf,
    /// Whether only whitelisted players (and operators) may join.
    pub whitelist: bool,
    /// When true, `/whitelist on` or `reload` kicks non-whitelisted online players.
    pub enforce_whitelist: bool,
    /// In online mode, whether players without a chat key cannot chat.
    pub enforce_secure_profile: bool,
    /// Seconds' worth of chat a player may write at once before they are
    /// disconnected; 0 or less is no limit.
    pub chat_spam_threshold_seconds: i32,
    /// The same for commands.
    pub command_spam_threshold_seconds: i32,
    /// The whitelist file, in vanilla's `whitelist.json` format.
    pub whitelist_file: PathBuf,
    /// The player-ban file, in vanilla's `banned-players.json` format.
    pub banned_players_file: PathBuf,
    /// The address-ban file, in vanilla's `banned-ips.json` format.
    pub banned_ips_file: PathBuf,
    /// The `server.properties` the settings came from, if any; `/whitelist
    /// on` and `off` write `white-list` back to it, as the official server does.
    pub properties_file: Option<PathBuf>,
    /// Read commands from standard input; set by the binary, not the file.
    pub console: bool,
    /// World seed.
    pub seed: i64,
    /// The official data-generator output used by vanilla terrain: holds
    /// `data`, `reports` and the biome placement table.
    pub worldgen_data: PathBuf,
    /// Chunk generation threads.
    pub generation_workers: usize,
    /// Directory holding the saved world.
    pub world_dir: PathBuf,
    pub autosave_interval_seconds: u64,
    pub session_server: String,
    /// Where names of players who are not online are looked up.
    pub profile_server: String,
    pub max_packet_bytes: usize,
    pub read_bytes_per_second: usize,
    pub login_timeout_ms: u64,
    pub outbound_queue_packets: usize,
}

impl ServerConfig {
    /// Defaults for everything but the provisioned registry files.
    pub fn with_registries(
        registry_manifest: PathBuf,
        registry_table: PathBuf,
        registries_report: PathBuf,
    ) -> Self {
        Self {
            address: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT),
            online_mode: true,
            max_players: DEFAULT_MAX_PLAYERS,
            motd: DEFAULT_MOTD.to_owned(),
            compression_threshold: Some(DEFAULT_COMPRESSION_THRESHOLD),
            view_distance: DEFAULT_VIEW_DISTANCE,
            game_mode: GameMode::Survival,
            difficulty: Difficulty::Easy,
            registry_manifest,
            registry_table,
            item_components: registries_report
                .parent()
                .map_or_else(PathBuf::new, |reports| {
                    reports.join(ITEM_COMPONENTS_BESIDE_REPORT)
                }),
            loot_data: registries_report
                .parent()
                .map_or_else(PathBuf::new, |reports| reports.join(DATA_BESIDE_REPORTS)),
            worldgen_data: registries_report
                .parent()
                .map_or_else(PathBuf::new, |reports| reports.join("..")),
            registries_report,
            ops_file: PathBuf::from(DEFAULT_OPS_FILE),
            whitelist: false,
            enforce_whitelist: false,
            enforce_secure_profile: true,
            chat_spam_threshold_seconds: DEFAULT_SPAM_THRESHOLD_SECONDS,
            command_spam_threshold_seconds: DEFAULT_SPAM_THRESHOLD_SECONDS,
            whitelist_file: PathBuf::from(DEFAULT_WHITELIST_FILE),
            banned_players_file: PathBuf::from(DEFAULT_BANNED_PLAYERS_FILE),
            banned_ips_file: PathBuf::from(DEFAULT_BANNED_IPS_FILE),
            properties_file: None,
            console: false,
            seed: 0,
            generation_workers: default_workers(),
            world_dir: PathBuf::from(DEFAULT_WORLD_DIR),
            autosave_interval_seconds: DEFAULT_AUTOSAVE_INTERVAL_SECONDS,
            session_server: MOJANG_SESSION_SERVER.to_owned(),
            profile_server: MOJANG_PROFILE_SERVER.to_owned(),
            max_packet_bytes: MAX_PACKET_WIRE_BYTES,
            read_bytes_per_second: DEFAULT_READ_BYTES_PER_SECOND,
            login_timeout_ms: DEFAULT_LOGIN_TIMEOUT_MS,
            outbound_queue_packets: DEFAULT_OUTBOUND_QUEUE_PACKETS,
        }
    }
}

/// One generation thread per core, leaving one core for the game loop and
/// connections.
pub fn default_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |cores| cores.get().saturating_sub(1))
        .clamp(*GENERATION_WORKERS.start(), *GENERATION_WORKERS.end())
}

const KEYS: [&str; 34] = [
    "worldgen_data",
    "bind_address",
    "port",
    "online_mode",
    "max_players",
    "motd",
    "network_compression_threshold",
    "view_distance",
    "game_mode",
    "difficulty",
    "registry_manifest",
    "registry_table",
    "registries_report",
    "seed",
    "generation_workers",
    "world_dir",
    "item_components",
    "loot_data",
    "ops_file",
    "whitelist",
    "enforce_whitelist",
    "enforce_secure_profile",
    "chat_spam_threshold_seconds",
    "command_spam_threshold_seconds",
    "whitelist_file",
    "banned_players_file",
    "banned_ips_file",
    "autosave_interval_seconds",
    "session_server",
    "profile_server",
    "max_packet_bytes",
    "read_bytes_per_second",
    "login_timeout_ms",
    "outbound_queue_packets",
];

fn integer<T: TryFrom<i64> + Copy + PartialOrd + std::fmt::Display>(
    table: &toml::map::Map<String, toml::Value>,
    key: &str,
    default: T,
    range: &RangeInclusive<T>,
) -> Result<T, String> {
    let Some(value) = table.get(key) else {
        return Ok(default);
    };
    value
        .as_integer()
        .and_then(|n| T::try_from(n).ok())
        .filter(|n| range.contains(n))
        .ok_or_else(|| {
            format!(
                "`server.{key}` must be an integer from {} to {}",
                range.start(),
                range.end()
            )
        })
}

fn text<'a>(
    table: &'a toml::map::Map<String, toml::Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    table
        .get(key)
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| format!("`server.{key}` must be a string"))
        })
        .transpose()
}

/// Parses the `[server]` table.
pub fn parse_server(value: &toml::Value) -> Result<ServerConfig, String> {
    let table = value
        .as_table()
        .ok_or_else(|| "`server` must be a TOML table".to_owned())?;
    if table.contains_key("terrain") {
        return Err(
            "`server.terrain` was removed: RustMC always generates the vanilla \
             Overworld; delete this line"
                .to_owned(),
        );
    }
    if let Some(key) = table.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!("unknown field `server.{key}`"));
    }
    let required = |key: &str| -> Result<PathBuf, String> {
        text(table, key)?
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| format!("`server.{key}` is required"))
    };
    let mut config = ServerConfig::with_registries(
        required("registry_manifest")?,
        required("registry_table")?,
        required("registries_report")?,
    );
    if let Some(value) = table.get("seed") {
        config.seed = value
            .as_integer()
            .ok_or_else(|| "`server.seed` must be a 64-bit integer".to_owned())?;
    }
    config.generation_workers = integer(
        table,
        "generation_workers",
        config.generation_workers,
        &GENERATION_WORKERS,
    )?;
    if let Some(dir) = text(table, "world_dir")? {
        if dir.is_empty() {
            return Err("`server.world_dir` must not be empty".to_owned());
        }
        config.world_dir = PathBuf::from(dir);
    }
    if let Some(dir) = text(table, "worldgen_data")? {
        config.worldgen_data = PathBuf::from(dir);
    }
    if let Some(dir) = text(table, "item_components")? {
        config.item_components = PathBuf::from(dir);
    }
    if let Some(dir) = text(table, "loot_data")? {
        config.loot_data = PathBuf::from(dir);
    }
    if let Some(file) = text(table, "ops_file")? {
        if file.is_empty() {
            return Err("`server.ops_file` must not be empty".to_owned());
        }
        config.ops_file = PathBuf::from(file);
    }
    if let Some(value) = table.get("whitelist") {
        config.whitelist = value
            .as_bool()
            .ok_or_else(|| "`server.whitelist` must be true or false".to_owned())?;
    }
    if let Some(value) = table.get("enforce_whitelist") {
        config.enforce_whitelist = value
            .as_bool()
            .ok_or_else(|| "`server.enforce_whitelist` must be true or false".to_owned())?;
    }
    if let Some(value) = table.get("enforce_secure_profile") {
        config.enforce_secure_profile = value
            .as_bool()
            .ok_or_else(|| "`server.enforce_secure_profile` must be true or false".to_owned())?;
    }
    config.chat_spam_threshold_seconds = integer(
        table,
        "chat_spam_threshold_seconds",
        config.chat_spam_threshold_seconds,
        &(i32::MIN..=i32::MAX),
    )?;
    config.command_spam_threshold_seconds = integer(
        table,
        "command_spam_threshold_seconds",
        config.command_spam_threshold_seconds,
        &(i32::MIN..=i32::MAX),
    )?;
    if let Some(file) = text(table, "whitelist_file")? {
        if file.is_empty() {
            return Err("`server.whitelist_file` must not be empty".to_owned());
        }
        config.whitelist_file = PathBuf::from(file);
    }
    if let Some(file) = text(table, "banned_players_file")? {
        if file.is_empty() {
            return Err("`server.banned_players_file` must not be empty".to_owned());
        }
        config.banned_players_file = PathBuf::from(file);
    }
    if let Some(file) = text(table, "banned_ips_file")? {
        if file.is_empty() {
            return Err("`server.banned_ips_file` must not be empty".to_owned());
        }
        config.banned_ips_file = PathBuf::from(file);
    }
    config.autosave_interval_seconds = integer(
        table,
        "autosave_interval_seconds",
        config.autosave_interval_seconds,
        &AUTOSAVE_INTERVAL_SECONDS,
    )?;
    if let Some(address) = text(table, "bind_address")? {
        let ip: IpAddr = address
            .parse()
            .map_err(|_| "`server.bind_address` must be an IP address".to_owned())?;
        config.address.set_ip(ip);
    }
    config
        .address
        .set_port(integer(table, "port", DEFAULT_PORT, &(0..=u16::MAX))?);
    if let Some(value) = table.get("online_mode") {
        config.online_mode = value
            .as_bool()
            .ok_or_else(|| "`server.online_mode` must be true or false".to_owned())?;
    }
    config.max_players = integer(table, "max_players", DEFAULT_MAX_PLAYERS, &MAX_PLAYERS)?;
    if let Some(motd) = text(table, "motd")? {
        if motd.len() > MAX_MOTD_BYTES {
            return Err(format!(
                "`server.motd` must be at most {MAX_MOTD_BYTES} bytes"
            ));
        }
        config.motd = motd.to_owned();
    }
    if let Some(value) = table.get("network_compression_threshold") {
        let threshold = value
            .as_integer()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| {
                "`server.network_compression_threshold` must be a 32-bit integer".to_owned()
            })?;
        config.compression_threshold = usize::try_from(threshold).ok();
    }
    config.view_distance = integer(
        table,
        "view_distance",
        DEFAULT_VIEW_DISTANCE,
        &VIEW_DISTANCE,
    )?;
    if let Some(mode) = text(table, "game_mode")? {
        config.game_mode = GameMode::from_name(mode).ok_or_else(|| {
            "`server.game_mode` must be survival, creative, adventure or spectator".to_owned()
        })?;
    }
    if let Some(diff) = text(table, "difficulty")? {
        config.difficulty = Difficulty::parse(diff).ok_or_else(|| {
            "`server.difficulty` must be peaceful, easy, normal or hard".to_owned()
        })?;
    }
    for (key, target) in [
        ("session_server", &mut config.session_server),
        ("profile_server", &mut config.profile_server),
    ] {
        if let Some(url) = text(table, key)? {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(format!("`server.{key}` must be an http(s) URL"));
            }
            url.clone_into(target);
        }
    }
    config.max_packet_bytes = integer(
        table,
        "max_packet_bytes",
        config.max_packet_bytes,
        &MAX_PACKET_BYTES,
    )?;
    config.read_bytes_per_second = integer(
        table,
        "read_bytes_per_second",
        config.read_bytes_per_second,
        &READ_BYTES_PER_SECOND,
    )?;
    config.login_timeout_ms = integer(
        table,
        "login_timeout_ms",
        config.login_timeout_ms,
        &LOGIN_TIMEOUT_MS,
    )?;
    config.outbound_queue_packets = integer(
        table,
        "outbound_queue_packets",
        config.outbound_queue_packets,
        &OUTBOUND_QUEUE_PACKETS,
    )?;
    Ok(config)
}

#[cfg(test)]
mod tests;
