//! Build a local-only Java 26.3 chunk ID table from official data reports.
//!
//! Why: the ids are Mojang's data, so every operator makes the table from their
//! own download.
//!
//! Usage: prepare_chunk_registry BLOCKS_REPORT REGISTRY_MANIFEST OUTPUT_JSON
//! The reports and output are operator-provisioned game data; keep them out of Git.

use std::{error::Error, fs, path::Path};

fn prepare(blocks: &Path, manifest: &Path, output: &Path) -> Result<(), Box<dyn Error>> {
    let encoded = rustmc_tools::prepare::chunk_table(blocks, manifest)?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(output, encoded)?;
    println!(
        "Prepared local Java 26.3 chunk ID table: {}",
        output.display()
    );
    Ok(())
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        eprintln!("usage: prepare_chunk_registry BLOCKS_REPORT REGISTRY_MANIFEST OUTPUT_JSON");
        std::process::exit(2);
    }
    if let Err(error) = prepare(
        Path::new(&args[0]),
        Path::new(&args[1]),
        Path::new(&args[2]),
    ) {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}
