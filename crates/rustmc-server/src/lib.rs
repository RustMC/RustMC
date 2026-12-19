#![forbid(unsafe_code)]

//! RustMC, a Minecraft Java server: configuration, protocol, world and the
//! server itself.

pub mod chunk_adapter;
pub mod commands;
pub mod discovery_bedrock;
pub mod discovery_java;
pub mod entity;
pub mod item;
pub mod java_packets;
pub mod java_wire;
pub mod loot;
pub mod net;
pub mod preview_data;
pub mod protocol;
pub mod recipes;
pub mod runtime;
pub mod server;
pub mod storage;
pub mod vanilla;
pub mod world;
pub mod worldgen;

use std::path::Path;

/// Configuration schema supported by the bootstrap and development CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub schema_version: u32,
    pub log_level: LogLevel,
    /// The server that `--run` starts.
    pub server: server::config::ServerConfig,
}

/// Diagnostic verbosity. Lifecycle control events are always emitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// This server's version and the commit it was built from.
pub fn version() -> String {
    format!(
        "RustMC {} ({}) for Minecraft Java {}",
        env!("CARGO_PKG_VERSION"),
        env!("RUSTMC_COMMIT"),
        chunk_adapter::SUPPORTED_VERSION
    )
}

/// Parse and validate a configuration document without exposing raw values in errors.
pub fn parse_config(input: &str) -> Result<Config, String> {
    let value: toml::Value =
        toml::from_str(input).map_err(|_| "malformed TOML; check syntax and quoting".to_owned())?;
    let table = value
        .as_table()
        .ok_or_else(|| "configuration must be a TOML table".to_owned())?;
    for key in table.keys() {
        match key.as_str() {
            "schema_version" | "log_level" | "server" => {}
            "listener" => {
                return Err(
                    "`listener` belonged to the removed terrain preview; configure `[server]` instead"
                        .to_owned(),
                );
            }
            _ => return Err(format!("unknown configuration field `{key}`")),
        }
    }
    let version = table
        .get("schema_version")
        .ok_or_else(|| "missing required field `schema_version`".to_owned())?
        .as_integer()
        .ok_or_else(|| "`schema_version` must be the integer 1".to_owned())?;
    if version != 1 {
        return Err("unsupported `schema_version`; supported version is 1".to_owned());
    }
    let level = table
        .get("log_level")
        .ok_or_else(|| "missing required field `log_level`".to_owned())?
        .as_str()
        .ok_or_else(|| "`log_level` must be a string".to_owned())?;
    let log_level = match level {
        "error" => LogLevel::Error,
        "warn" => LogLevel::Warn,
        "info" => LogLevel::Info,
        "debug" => LogLevel::Debug,
        "trace" => LogLevel::Trace,
        _ => {
            return Err(
                "invalid `log_level`; choose error, warn, info, debug, or trace".to_owned(),
            );
        }
    };
    let server = server::config::parse_server(
        table
            .get("server")
            .ok_or_else(|| "missing required table `server`".to_owned())?,
    )?;
    Ok(Config {
        schema_version: 1,
        log_level,
        server,
    })
}

/// Read and validate a configuration file without writing to disk.
pub fn check_config(path: &Path) -> Result<Config, String> {
    let input = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read configuration file: {error}"))?;
    parse_config(&input)
}

#[cfg(test)]
mod tests;
