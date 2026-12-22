#![forbid(unsafe_code)]

//! RustMC, a Minecraft Java server: configuration, protocol, world and the
//! server itself.
//!
//! Why: the program, its tests and the tools in `rustmc-tools` share this code.
//! Only what those need is public: of a private module the compiler reports what
//! nobody uses.

pub mod chunk_adapter;
mod commands;
pub mod discovery_bedrock;
mod discovery_java;
pub mod item;
pub mod java_packets;
mod java_wire;
mod loot;
mod net;
mod protocol;
mod recipes;
pub mod registry_manifest;
pub mod runtime;
pub mod server;
pub mod storage;
pub mod vanilla;
mod world;
pub mod worldgen;

use std::path::Path;

/// A checked TOML configuration (`--run`, `--check-config`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub schema_version: u32,
    /// Things worth telling the operator that do not stop the server.
    pub notices: Vec<String>,
    /// The server that `--run` starts.
    pub server: server::config::ServerConfig,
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
    let mut notices = Vec::new();
    for key in table.keys() {
        match key.as_str() {
            "schema_version" | "server" => {}
            // Required up to 0.2.1, although nothing read it; configurations
            // written for those versions still start.
            "log_level" => notices.push(
                "`log_level` never had an effect and was removed; delete this line".to_owned(),
            ),
            "listener" => {
                return Err(
                    "`[listener]` belonged to the removed terrain preview; delete that table and configure `[server]`"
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
    let server = server::config::parse_server(
        table
            .get("server")
            .ok_or_else(|| "missing required table `server`".to_owned())?,
    )?;
    Ok(Config {
        schema_version: 1,
        notices,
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
