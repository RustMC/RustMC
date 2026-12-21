//! Prepare the registry manifest (identifiers and tags) that a `server.toml`
//! setup needs, from the official 26.3 server archive.
//!
//! Why: the lists are Mojang's data, so every operator makes them from their
//! own download.
use serde_json::Value;
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const SHA1: &str = "33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c";
const INNER: &str = "META-INF/versions/26.3/server-26.3.jar";
struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(program: &str, args: &[&str]) -> Result<Vec<u8>, Box<dyn Error>> {
    let output = Command::new(program).args(args).output()?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(output.stdout)
}

fn prepare(archive: &Path, output: &Path, report: &Path) -> Result<(), Box<dyn Error>> {
    let archive_arg = archive.to_str().ok_or("non-UTF8 archive path")?;
    let actual = String::from_utf8(command("sha1sum", &[archive_arg])?)?;
    if actual.split_whitespace().next() != Some(SHA1) {
        return Err("official Java 26.3 server archive SHA-1 mismatch".into());
    }
    let version: Value =
        serde_json::from_slice(&command("unzip", &["-p", archive_arg, "version.json"])?)?;
    if version["id"] != "26.3" || version["protocol_version"] != 777 {
        return Err("archive version metadata is not Java 26.3 / 777".into());
    }
    let temp_path = std::env::temp_dir().join(format!("rustmc-registry-{}", std::process::id()));
    fs::create_dir(&temp_path)?;
    let temp = TempDir(temp_path);
    let inner = temp.0.join("server-26.3.jar");
    fs::write(&inner, command("unzip", &["-p", archive_arg, INNER])?)?;
    let extract = temp.0.join("extracted");
    let inner_arg = inner.to_str().ok_or("non-UTF8 temporary path")?;
    let extract_arg = extract.to_str().ok_or("non-UTF8 temporary path")?;
    command("unzip", &["-q", "-o", inner_arg, "-d", extract_arg])?;
    fs::write(
        output,
        rustmc_tools::prepare::registry_manifest(&extract, report)?,
    )?;
    println!("Wrote {}", output.display());
    println!("Keep this generated manifest local; do not commit or redistribute it.");
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 4 {
        return Err("usage: prepare_registry_manifest OFFICIAL_SERVER_JAR LOCAL_OUTPUT_TOML OFFICIAL_REGISTRIES_REPORT".into());
    }
    prepare(
        Path::new(&args[1]),
        Path::new(&args[2]),
        Path::new(&args[3]),
    )
}
