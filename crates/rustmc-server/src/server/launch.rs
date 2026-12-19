//! Starting a server with one command in the folder it is run from, the way
//! the official server starts: `eula.txt`, `server.properties`, go.
//!
//! Why: anyone who has run a Minecraft server before, and any panel that can
//! run one, should be able to run RustMC without reading a manual.
//! Done: the EULA question, `server.properties`, preparing the official data
//! on the first start, and the command line options `nogui` and `--port`.
//! Not done: a graphical window; `whitelist.json` and the ban lists.
//!
//! Sources: minecraft.wiki `Server.properties` and `Tutorial:Setting up a
//! Java Edition server` (the two files, `nogui`, `--port`).

use std::fs;
use std::path::Path;

use super::config::ServerConfig;
#[cfg(test)]
use super::config::TerrainKind;

mod official;
pub(crate) mod properties;
pub mod tables;

pub const EULA_FILE: &str = "eula.txt";
pub const PROPERTIES_FILE: &str = "server.properties";
/// What a new `eula.txt` says. The agreement is Mojang's: the first start
/// downloads their server to prepare its data.
const EULA_TEXT: &str = "\
# RustMC downloads the official Minecraft server once, to prepare its data.
# Changing false to true means you agree to its EULA: https://aka.ms/MinecraftEULA
eula=false
";
/// Server panels look for this sentence to offer a button for agreeing.
const EULA_REQUEST: &str =
    "You need to agree to the EULA in order to run the server. Go to eula.txt for more info.";

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Used instead of `server-port`.
    pub port: Option<u16>,
}

impl Options {
    /// Reads the options of the official server that apply here.
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                // There is no window to leave out.
                "nogui" | "--nogui" => {}
                "--port" => {
                    let port = args.next().and_then(|port| port.parse().ok());
                    options.port = Some(port.ok_or("--port needs a number from 0 to 65535")?);
                }
                java if java.starts_with("-Xm") => {
                    return Err(format!(
                        "{java} is an option of Java. RustMC takes the memory it needs; leave it out"
                    ));
                }
                other => return Err(format!("unknown option {other}")),
            }
        }
        Ok(options)
    }
}

/// Why there is nothing to run.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// The operator has to agree to the EULA first.
    Eula,
    /// A setting cannot be used.
    Setting(String),
    /// The official data could not be prepared.
    Data(String),
}

/// Whether `eula.txt` agrees; writes the file if there is none.
fn agreed(folder: &Path) -> Result<bool, String> {
    let path = folder.join(EULA_FILE);
    if !path.exists() {
        fs::write(&path, EULA_TEXT).map_err(|error| format!("{EULA_FILE}: {error}"))?;
        return Ok(false);
    }
    let text = fs::read_to_string(&path).map_err(|error| format!("{EULA_FILE}: {error}"))?;
    Ok(properties::value(&properties::parse(&text), "eula").eq_ignore_ascii_case("true"))
}

/// Gets `folder` ready and returns what to run.
pub fn prepare(folder: &Path, options: &Options) -> Result<ServerConfig, Stop> {
    let settings = properties::load(&folder.join(PROPERTIES_FILE)).map_err(Stop::Setting)?;
    let base = ServerConfig::with_registries("".into(), "".into(), "".into());
    // Read before anything slow, so that a typing mistake shows at once.
    let mut config = properties::apply(&settings, folder, base).map_err(Stop::Setting)?;
    if let Some(port) = options.port {
        config.address.set_port(port);
    }
    if !agreed(folder).map_err(Stop::Setting)? {
        println!("{EULA_REQUEST}");
        return Err(Stop::Eula);
    }
    let data = official::prepare(folder).map_err(Stop::Data)?;
    let paths = ServerConfig::with_registries(data.manifest, data.tables, data.registries);
    Ok(ServerConfig {
        registry_manifest: paths.registry_manifest,
        registry_table: paths.registry_table,
        registries_report: paths.registries_report,
        item_components: paths.item_components,
        loot_data: paths.loot_data,
        worldgen_data: paths.worldgen_data,
        #[cfg(test)]
        terrain: TerrainKind::Vanilla,
        console: true,
        ..config
    })
}

#[cfg(test)]
mod tests;
