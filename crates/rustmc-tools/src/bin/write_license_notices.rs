//! Writes the licence texts of every library inside the released programs.
//!
//! Why: the licences of those libraries ask for their text and copyright
//! lines to go along with the binary.
//! Done: reads the licence and notice files each library ships, also those
//! of sources it includes, for the
//! dependencies `cargo metadata` resolves for one target. A library without
//! such a file stops the release.
//! TODO: the Rust standard library, whose licence (MIT OR Apache-2.0) is named
//! in the header.
//!
//! Usage: write_license_notices TARGET OUTPUT

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// File names licences and notices go by, compared in lower case.
const NAMES: [&str; 5] = ["license", "licence", "copying", "notice", "unlicense"];
/// Our own packages, which the release's LICENSE file covers.
const FIRST_PARTY: [&str; 2] = ["rustmc-server", "rustmc-tools"];

/// The licence files of a library, and those one folder down: a library that
/// brings sources of others keeps their licences there.
fn texts(folder: &Path) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut texts = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            let inside = path.file_name().unwrap_or_default().to_string_lossy();
            for (name, text) in texts_in(&path)? {
                texts.push((format!("{inside}/{name}"), text));
            }
        }
    }
    texts.extend(texts_in(folder)?);
    texts.sort();
    Ok(texts)
}

fn texts_in(folder: &Path) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut texts = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        if path.is_file() && NAMES.iter().any(|known| lower.starts_with(known)) {
            texts.push((name.to_owned(), fs::read_to_string(&path)?));
        }
    }
    Ok(texts)
}

fn notices(target: &str) -> Result<String, Box<dyn Error>> {
    let result = Command::new("cargo")
        .args(["metadata", "--locked", "--format-version", "1"])
        .args(["--filter-platform", target])
        .output()?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned().into());
    }
    let metadata: Value = serde_json::from_slice(&result.stdout)?;
    let resolved: Vec<&str> = metadata["resolve"]["nodes"]
        .as_array()
        .ok_or("no resolved packages in Cargo metadata")?
        .iter()
        .filter_map(|node| node["id"].as_str())
        .collect();
    let mut libraries = BTreeMap::new();
    for package in metadata["packages"].as_array().ok_or("no packages")? {
        let field = |name: &str| package[name].as_str().unwrap_or_default().to_owned();
        if FIRST_PARTY.contains(&field("name").as_str())
            || !resolved.contains(&field("id").as_str())
        {
            continue;
        }
        let folder = Path::new(
            package["manifest_path"]
                .as_str()
                .ok_or("no manifest path")?,
        )
        .parent()
        .ok_or("no package folder")?
        .to_path_buf();
        let found = texts(&folder)?;
        if found.is_empty() {
            return Err(format!("{} ships no licence text", field("name")).into());
        }
        libraries.insert((field("name"), field("version")), (field("license"), found));
    }
    let mut out = String::from(
        "RustMC is licensed under Apache-2.0, see LICENSE. It contains the libraries\n\
         listed here under their own licences, and the Rust standard library\n\
         (MIT OR Apache-2.0, https://www.rust-lang.org/policies/licenses).\n",
    );
    for ((name, version), (license, found)) in &libraries {
        out += &format!("\n{:=<78}\n{name} {version}: {license}\n", "");
        for (file, text) in found {
            out += &format!("{:-<78}\n{file}\n\n{}\n", "", text.trim_end());
        }
    }
    println!("{} libraries for {target}", libraries.len());
    Ok(out)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [target, output] = args.as_slice() else {
        return Err("usage: write_license_notices TARGET OUTPUT".into());
    };
    fs::write(output, notices(target)?)?;
    Ok(())
}
