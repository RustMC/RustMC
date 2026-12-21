//! Draws and times the trees of an official data pack.
//!
//! Why: whether a tree looks right is judged best by looking at it.
//!
//! Run with `RUSTMC_VANILLA_DATA` naming the folder that holds `data` and
//! `reports`, optionally `RUSTMC_TREE=name` for one feature:
//! `cargo test --release -p rustmc-server tree::tests::survey -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Instant;

use super::*;
use crate::vanilla::feature::BlockTags;

fn pack() -> (PathBuf, BlockTable) {
    let root = PathBuf::from(std::env::var("RUSTMC_VANILLA_DATA").expect("RUSTMC_VANILLA_DATA"));
    let tags = BlockTags::load(&root).expect("tags");
    let table = BlockTable::load(&root.join("reports/blocks.json"), tags).expect("report");
    (root, table)
}

enum Either {
    Tree(Box<Tree>),
    Fallen(Box<FallenTree>),
}

impl Either {
    fn place(&self, region: &mut Region<'_>, random: &mut DecorationRandom) -> bool {
        match self {
            Self::Tree(tree) => tree.place(region, random, 8, GROUND, 8),
            Self::Fallen(tree) => tree.place(region, random, 8, GROUND, 8),
        }
    }
}

fn features(root: &std::path::Path, loader: &Loader<'_>) -> Vec<(String, Either)> {
    let folder = root.join("data/minecraft/worldgen/feature");
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("features")
        .filter_map(|entry| Some(entry.ok()?.path().file_stem()?.to_str()?.to_owned()))
        .collect();
    names.sort();
    let mut found = Vec::new();
    for name in names {
        let Ok(document) = loader.document("feature", &name) else {
            continue;
        };
        let parsed = match kind(&document) {
            Some("tree") => Tree::parse(&document, loader).map(|tree| Either::Tree(Box::new(tree))),
            Some("fallen_tree") => {
                FallenTree::parse(&document, loader).map(|tree| Either::Fallen(Box::new(tree)))
            }
            _ => continue,
        };
        found.push((
            name.clone(),
            parsed.unwrap_or_else(|error| panic!("{name}: {error}")),
        ));
    }
    found
}

fn letter(table: &BlockTable, state: State) -> char {
    match table.property(state, "axis") {
        Some("y") => return '|',
        Some("x") => return '=',
        Some("z") => return '/',
        _ => {}
    }
    if table.is_leaves(state) {
        return '#';
    }
    match table.name(state).trim_start_matches("minecraft:") {
        "vine" | "pale_hanging_moss" => 'v',
        "bee_nest" => 'B',
        "cocoa" => 'c',
        "shelf_mushroom" => 'S',
        "leaf_litter" => ',',
        "mangrove_roots" => 'R',
        "mangrove_propagule" => 'p',
        "red_mushroom" | "brown_mushroom" => 'm',
        _ => '?',
    }
}

fn draw(table: &BlockTable, blocks: &[(Pos, State)]) {
    let span = |of: fn(&Pos) -> i32| {
        let values = || blocks.iter().map(|(at, _)| of(at));
        (values().min().unwrap_or(0), values().max().unwrap_or(0))
    };
    let (x, y, z) = (span(|p| p.0), span(|p| p.1), span(|p| p.2));
    println!(
        "  size {}x{}x{}; side view, then layers from the top",
        x.1 - x.0 + 1,
        y.1 - y.0 + 1,
        z.1 - z.0 + 1
    );
    let cells: std::collections::HashMap<Pos, State> = blocks.iter().copied().collect();
    for row in (y.0..=y.1).rev() {
        let side: String = (x.0..=x.1)
            .map(|x| {
                // The cut through the trunk, then anything before or behind.
                std::iter::once(8)
                    .chain(z.0..=z.1)
                    .find_map(|z| cells.get(&(x, row, z)))
                    .map_or('.', |state| letter(table, *state))
            })
            .collect();
        println!("  {:>3} {side}", row - GROUND);
    }
    let layers: Vec<i32> = (y.0..=y.1).rev().collect();
    for group in layers.chunks(8) {
        for z in z.0..=z.1 {
            let mut line = String::from("   ");
            for y in group {
                line.push(' ');
                line.extend((x.0..=x.1).map(|x| {
                    cells
                        .get(&(x, *y, z))
                        .map_or('.', |state| letter(table, *state))
                }));
            }
            println!("{line}");
        }
        println!();
    }
}

#[test]
#[ignore = "draws the trees of an official data pack"]
fn draw_every_tree() {
    let (root, table) = pack();
    let loader = Loader::new(&table, &root);
    let chunks = flat(&table);
    let only = std::env::var("RUSTMC_TREE").ok();
    let seeds = if only.is_some() { 6 } else { 1 };
    for (name, tree) in features(&root, &loader) {
        if only.as_ref().is_some_and(|wanted| *wanted != name) {
            continue;
        }
        for seed in 0..seeds {
            let mut region = Region::new(&table, refs(&chunks));
            let placed = tree.place(&mut region, &mut DecorationRandom::new(seed));
            println!("{name} seed {seed} placed {placed}");
            draw(&table, &grown(&region));
        }
    }
}

#[test]
#[ignore = "times the trees of an official data pack"]
fn time_every_tree() {
    const RUNS: i64 = 400;
    let (root, table) = pack();
    let loader = Loader::new(&table, &root);
    let chunks = flat(&table);
    for (name, tree) in features(&root, &loader) {
        let (mut placed, mut writes) = (0, 0);
        let mut spent = std::time::Duration::ZERO;
        for seed in 0..RUNS {
            let mut region = Region::new(&table, refs(&chunks));
            // One write in each chunk first, so that the copies every region
            // makes once are not charged to the tree.
            for (x, z) in [
                (0, 0),
                (-1, 0),
                (0, -1),
                (-1, -1),
                (16, 0),
                (0, 16),
                (16, 16),
                (-1, 16),
                (16, -1),
            ] {
                for y in [GROUND - 1, GROUND, GROUND + 16] {
                    region.set(x, y, z, 1);
                }
            }
            let mut random = DecorationRandom::new(seed);
            let start = Instant::now();
            placed += i64::from(tree.place(&mut region, &mut random));
            spent += start.elapsed();
            writes += region.finish().writes.iter().map(Vec::len).sum::<usize>();
        }
        println!(
            "{name:<36} {:>7.2} us  placed {placed}/{RUNS}  {} writes",
            spent.as_secs_f64() * 1e6 / RUNS as f64,
            writes / RUNS as usize
        );
    }
}
