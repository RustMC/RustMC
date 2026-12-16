//! Prepares everything a RustMC server needs from the official server file.
//!
//! Why: RustMC contains none of Mojang's data, so an operator makes it from
//! their own copy. This turns that into one command.
//! Done: checks the file, runs the official data generator in it, writes the
//! registry manifest, the id table and a ready `server.toml`.
//! Not done: downloading the official server; it has its own licence terms.
//!
//! Usage: `rustmc-setup SERVER_JAR [FOLDER]`

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use rustmc_tools::prepare::{chunk_table, registry_manifest};
use sha1::{Digest, Sha1};

/// SHA-1 of the official 26.3 server, as Mojang publishes it.
const SERVER_SHA1: &str = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c";
const SERVER_URL: &str =
    "https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar";
const DEFAULT_FOLDER: &str = "rustmc";
const DATA_GENERATOR: &str = "-DbundlerMainClass=net.minecraft.data.Main";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The configuration of a new server. Paths are written as TOML literal
/// strings, so Windows paths need no escaping.
fn configuration(folder: &Path, seed: i64) -> Result<String, Box<dyn Error>> {
    let path = |name: &str| -> Result<String, Box<dyn Error>> {
        let path = folder.join(name);
        let text = path.to_str().ok_or("the folder's path is not valid text")?;
        if text.contains('\'') {
            return Err("the folder's path may not contain a ' character".into());
        }
        Ok(format!("'{text}'"))
    };
    Ok(format!(
        "# RustMC server. Every setting: docs/SERVER.md\n\
         schema_version = 1\n\
         log_level = \"info\"\n\
         \n\
         [server]\n\
         motd = \"A RustMC server\"\n\
         port = 25565\n\
         # false lets players in without checking their Minecraft account.\n\
         online_mode = true\n\
         max_players = 20\n\
         view_distance = 12\n\
         game_mode = \"survival\"\n\
         terrain = \"vanilla\"\n\
         # Used for a new world only; a saved world keeps its seed.\n\
         seed = {seed}\n\
         world_dir = {}\n\
         ops_file = {}\n\
         \n\
         # Prepared by rustmc-setup from the official server.\n\
         registry_manifest = {}\n\
         registry_table = {}\n\
         registries_report = {}\n",
        path("world")?,
        path("ops.json")?,
        path("registries.toml")?,
        path("blocks.json")?,
        path("official/reports/registries.json")?,
    ))
}

fn setup(archive: &Path, folder: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let bytes = fs::read(archive).map_err(|error| format!("{}: {error}", archive.display()))?;
    if hex(&Sha1::digest(&bytes)) != SERVER_SHA1 {
        return Err(format!(
            "{} is not the official Minecraft Java 26.3 server.\nDownload it from {SERVER_URL}",
            archive.display()
        )
        .into());
    }
    fs::create_dir_all(folder)?;
    // Absolute, so that the server starts from any folder.
    let folder = std::path::absolute(folder)?;
    let archive = std::path::absolute(archive)?;
    let config = folder.join("server.toml");
    if config.exists() {
        return Err(format!("{} already exists; nothing was changed", config.display()).into());
    }
    let official = folder.join("official");
    println!("Running Mojang's data generator (needs Java 25) ...");
    let output = Command::new("java")
        .arg(DATA_GENERATOR)
        .arg("-jar")
        .arg(&archive)
        .args(["--server", "--reports", "--output"])
        .arg(&official)
        // The generator unpacks its libraries into the working directory.
        .current_dir(&folder)
        .output()
        .map_err(|error| format!("Java could not be started: {error}. Install Java 25."))?;
    if !output.status.success() {
        return Err(format!(
            "the data generator failed; it needs Java 25.\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    for leftover in ["libraries", "versions", "logs"] {
        let leftover = folder.join(leftover);
        if leftover.is_dir() {
            fs::remove_dir_all(leftover)?;
        }
    }
    println!("Writing the id tables ...");
    let reports = official.join("reports");
    let manifest = folder.join("registries.toml");
    fs::write(
        &manifest,
        registry_manifest(&official, &reports.join("registries.json"))?,
    )?;
    fs::write(
        folder.join("blocks.json"),
        chunk_table(&reports.join("blocks.json"), &manifest)?,
    )?;
    let mut seed = [0; 8];
    rustmc_server::net::crypto::random_bytes(&mut seed)
        .map_err(|_| "no random numbers available")?;
    // Last, so that a setup that stopped early can simply be run again.
    fs::write(&config, configuration(&folder, i64::from_be_bytes(seed))?)?;
    Ok(config)
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (archive, folder) = match args.as_slice() {
        [archive] => (archive.as_path(), Path::new(DEFAULT_FOLDER)),
        [archive, folder] => (archive.as_path(), folder.as_path()),
        _ => {
            eprintln!(
                "usage: rustmc-setup SERVER_JAR [FOLDER]\n\
                 SERVER_JAR is the official Minecraft Java 26.3 server:\n{SERVER_URL}"
            );
            return ExitCode::from(2);
        }
    };
    match setup(archive, folder) {
        Ok(config) => {
            println!(
                "\nReady. Start the server with:\n  rustmc-server --run \"{}\"",
                config.display()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_configuration_is_one_the_server_accepts() {
        let folder = std::path::absolute("some folder").expect("path");
        let text = configuration(&folder, -5).expect("configuration");
        let parsed = rustmc_server::parse_config(&text).expect("accepted");
        let server = parsed.server.expect("a server table");
        assert_eq!(server.seed, -5);
        assert_eq!(server.world_dir, folder.join("world"));
        assert!(server.online_mode);
        assert!(configuration(Path::new("it's here"), 0).is_err());
    }

    #[test]
    fn another_file_is_refused_before_anything_is_written() {
        let folder = std::env::temp_dir().join(format!("rustmc-setup-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let archive = folder.join("server.jar");
        fs::write(&archive, b"not the server").expect("write");
        let target = folder.join("target");
        assert!(setup(&archive, &target).is_err());
        assert!(!target.exists());
        let _ = fs::remove_dir_all(&folder);
    }
}
