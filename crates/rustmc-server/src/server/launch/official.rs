//! The data RustMC needs from the official server, prepared once.
//!
//! Why: block ids, items and terrain settings are Mojang's and not part of
//! RustMC, so the first start makes them from Mojang's own download, after the
//! operator agreed to the EULA.
//! Done: using a `server.jar` that lies beside the server or downloading it,
//! checking it, running the data generator in it, and writing the id tables.
//! A start that was interrupted begins again.
//! Not done: working without Java on the first start; the data can be copied
//! from another computer instead.
//!
//! Sources: Mojang's version list
//! (`piston-meta.mojang.com/mc/game/version_manifest_v2.json`) for the address
//! and checksum; minecraft.wiki `Tutorial:Running the data generator`.

use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha1::{Digest, Sha1};

use super::tables::{chunk_table, registry_manifest};
use crate::chunk_adapter::SUPPORTED_VERSION;

/// SHA-1 of the official 26.3 server, as Mojang publishes it.
const SERVER_SHA1: &str = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c";
const DOWNLOADS: &str = "https://piston-data.mojang.com/v1/objects";
/// Longest the download may take, for slow connections.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(1_800);
/// More than the official server has, so that nothing else fills the disk.
const MAX_SERVER_BYTES: u64 = 256 * 1_048_576;
const COPY_BUFFER_BYTES: usize = 64 * 1_024;
const SERVER_FILE: &str = "server.jar";
/// Enough for the generator, which ran with 256 MB; by itself Java takes a
/// share of all memory, too much or too little on rented servers.
const JAVA_MEMORY: &str = "-Xmx384M";
const DATA_GENERATOR: &str = "-DbundlerMainClass=net.minecraft.data.Main";
/// What the generator makes. It empties its folder of everything else, so the
/// other files stay outside.
const GENERATED: &str = "generated";
const MANIFEST_FILE: &str = "registries.toml";
const TABLES_FILE: &str = "blocks.json";

/// The prepared files.
pub struct Official {
    pub manifest: PathBuf,
    pub tables: PathBuf,
    pub registries: PathBuf,
}

/// Copies `from` to `to` and returns the SHA-1 of what was copied.
fn copy(mut from: impl Read, mut to: impl Write) -> std::io::Result<String> {
    let mut hash = Sha1::new();
    let mut buffer = vec![0; COPY_BUFFER_BYTES];
    loop {
        let count = from.read(&mut buffer)?;
        if count == 0 {
            to.flush()?;
            let digest = hash.finalize();
            return Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect());
        }
        hash.update(&buffer[..count]);
        to.write_all(&buffer[..count])?;
    }
}

/// Puts the official server at `target`, from `beside` if it is the right one.
fn fetch(beside: &Path, target: &Path) -> Result<(), Box<dyn Error>> {
    if beside.is_file() && copy(File::open(beside)?, File::create(target)?)? == SERVER_SHA1 {
        println!("Using the official server in {}", beside.display());
        return Ok(());
    }
    println!("Downloading the official {SUPPORTED_VERSION} server from Mojang ...");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .get(format!("{DOWNLOADS}/{SERVER_SHA1}/{SERVER_FILE}"))
        .call()
        .map_err(|error| {
            format!(
                "the download failed: {error}. You can put the official server.jar here yourself"
            )
        })?;
    let body = response.body_mut().as_reader().take(MAX_SERVER_BYTES);
    if copy(body, File::create(target)?)? != SERVER_SHA1 {
        return Err("the download is damaged; start again to repeat it".into());
    }
    Ok(())
}

/// The `java` to run: the one of `JAVA_HOME`, else the one on the path.
fn java() -> PathBuf {
    env::var_os("JAVA_HOME")
        .filter(|home| !home.is_empty())
        .map(|home| Path::new(&home).join("bin").join("java"))
        .unwrap_or_else(|| "java".into())
}

/// Runs the official data generator of `server` in `folder`.
fn generate(java: &Path, server: &Path, folder: &Path) -> Result<(), Box<dyn Error>> {
    println!("Preparing blocks, items and terrain ...");
    let output = Command::new(java)
        .args([JAVA_MEMORY, DATA_GENERATOR])
        .arg("-jar")
        .arg(server)
        .args(["--server", "--reports", "--output"])
        .arg(folder.join(GENERATED))
        // It unpacks its libraries into the working directory.
        .current_dir(folder)
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "Mojang's data generator failed; it needs Java 25.\n{}{}",
            String::from_utf8_lossy(&output.stdout),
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
    Ok(())
}

fn make(base: &Path, folder: &Path) -> Result<(), Box<dyn Error>> {
    let java = java();
    // Asked before the download, which would be in vain.
    Command::new(&java).arg("-version").output().map_err(|_| {
        "the first start needs Java 25 to read Mojang's data. Install it and start again; \
         later starts do not use Java"
    })?;
    // Absolute, because the generator runs in another directory.
    let unfinished = std::path::absolute(folder.with_extension("unfinished"))?;
    if unfinished.exists() {
        fs::remove_dir_all(&unfinished)?;
    }
    fs::create_dir_all(&unfinished)?;
    let server = unfinished.join(SERVER_FILE);
    fetch(&base.join(SERVER_FILE), &server)?;
    generate(&java, &server, &unfinished)?;
    fs::remove_file(&server)?;
    let generated = unfinished.join(GENERATED);
    let reports = generated.join("reports");
    let manifest = unfinished.join(MANIFEST_FILE);
    fs::write(
        &manifest,
        registry_manifest(&generated, &reports.join("registries.json"))?,
    )?;
    fs::write(
        unfinished.join(TABLES_FILE),
        chunk_table(&reports.join("blocks.json"), &manifest)?,
    )?;
    // Last, so that the folder only ever exists complete.
    fs::rename(&unfinished, folder)?;
    Ok(())
}

/// The prepared data below `base`, made now if this is the first start.
pub fn prepare(base: &Path) -> Result<Official, String> {
    let folder = base.join(format!("official-{}", SUPPORTED_VERSION.replace('.', "-")));
    if !folder.is_dir() {
        make(base, &folder).map_err(|error| error.to_string())?;
    }
    Ok(Official {
        manifest: folder.join(MANIFEST_FILE),
        tables: folder.join(TABLES_FILE),
        registries: folder
            .join(GENERATED)
            .join("reports")
            .join("registries.json"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_complete_and_has_the_known_checksum() {
        let mut copied = Vec::new();
        // The example of RFC 3174.
        let hash = copy(&b"abc"[..], &mut copied).expect("copy");
        assert_eq!(hash, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(copied, b"abc");
    }
}
