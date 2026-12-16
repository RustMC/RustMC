//! Decoration: everything placed on finished terrain, from ores to snow.
//!
//! Why: the official data describes ores, plants, lakes and caves as placed
//! features. They are compiled once into enums over block state ids and then
//! run per chunk against a [`Region`] of 3x3 chunks.
//! Done: the eleven generation steps with the game's feature order and seeds.
//! Not done: structures; see the submodules for single features.
//!
//! Sources: the official 26.3 data files; minecraft.wiki `Feature`, `Placed
//! feature`, `Configured feature`; docs/PROVENANCE.md for seeds and order.

mod basic;
mod cave;
mod dripstone;
pub mod feature;
mod frost;
mod growth;
mod hollow;
mod multiface;
mod ore;
mod patch;
pub mod placement;
pub mod plants;
pub mod predicate;
pub mod provider;
mod schedule;
mod sculk;
pub mod simplex;
pub mod tree;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use self::feature::{Climate, Placer};
use self::placement::Placed;
use self::provider::{Loader, float_or, need};
use super::biomes::Blur;
use super::region::Decoration;
use super::{BlockTable, MIN_Y, Region, State};
use crate::vanilla::random::DecorationRandom;

/// A placed feature at its place in the order.
#[derive(Debug)]
struct Entry {
    id: String,
    step: i32,
    ordinal: i32,
    feature: Placed,
    /// Whether each biome lists the feature in any step, by biome number.
    biomes: Vec<bool>,
}

/// The decoration of one dimension, shared by every generating thread.
#[derive(Debug)]
pub struct Decorator {
    /// All features by step, then ordinal.
    entries: Vec<Entry>,
    /// Per biome number, one bit for each entry it runs.
    runs: Vec<Vec<u64>>,
    climates: Vec<Climate>,
    /// Still water, and the column of bubbles magma turns it into.
    bubbles: Option<(State, State)>,
    unsupported: BTreeMap<String, String>,
}

impl Decorator {
    /// Compiles the features of the named biomes. The order of the names is
    /// the order of the dimension's biome source, and a name's position is
    /// the biome number chunks store.
    pub fn load(
        data_dir: &Path,
        blocks: &Arc<BlockTable>,
        biome_names: &[String],
    ) -> Result<Self, String> {
        Self::from_loader(&Loader::new(blocks, data_dir), biome_names)
    }

    /// As [`Self::load`], with documents supplied through the loader.
    pub fn from_loader(loader: &Loader<'_>, biome_names: &[String]) -> Result<Self, String> {
        let mut lists: Vec<Vec<Vec<String>>> = Vec::with_capacity(biome_names.len());
        let mut climates = Vec::with_capacity(biome_names.len());
        let mut inline: BTreeMap<String, Value> = BTreeMap::new();
        for name in biome_names {
            let biome = loader.document("biome", name)?;
            climates.push(Climate {
                temperature: float_or(&biome, "temperature", 0.5)?,
                frozen: biome.get("temperature_modifier").and_then(Value::as_str) == Some("frozen"),
                precipitation: biome
                    .get("has_precipitation")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            });
            let steps = need(&biome, "features")?
                .as_array()
                .ok_or_else(|| format!("{name}: features is not a list"))?;
            let mut list = Vec::with_capacity(steps.len());
            for (step, features) in steps.iter().enumerate() {
                let features = match features {
                    Value::Array(many) => many.as_slice(),
                    one => std::slice::from_ref(one),
                };
                let mut ids = Vec::with_capacity(features.len());
                for (index, feature) in features.iter().enumerate() {
                    ids.push(match feature.as_str() {
                        Some(id) => id.to_owned(),
                        None => {
                            let id = format!("{name}/{step}/{index}");
                            inline.insert(id.clone(), feature.clone());
                            id
                        }
                    });
                }
                list.push(ids);
            }
            lists.push(list);
        }
        let steps = schedule::order(&lists).ok_or("the biomes' feature orders contradict")?;
        let mut entries = Vec::new();
        for (step, ids) in steps.into_iter().enumerate() {
            for (ordinal, id) in ids.into_iter().enumerate() {
                let biomes = lists
                    .iter()
                    .map(|steps| steps.iter().any(|ids| ids.contains(&id)))
                    .collect();
                let document = inline
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| Value::from(id.as_str()));
                entries.push(Entry {
                    feature: Placed::parse(&document, loader),
                    step: step as i32,
                    ordinal: ordinal as i32,
                    biomes,
                    id,
                });
            }
        }
        let runs = lists
            .iter()
            .map(|steps| {
                let mut bits = vec![0u64; entries.len().div_ceil(64)];
                for (index, entry) in entries.iter().enumerate() {
                    let listed = steps
                        .get(entry.step as usize)
                        .is_some_and(|ids| ids.contains(&entry.id));
                    // What can draw nothing is not run at all.
                    if listed && !entry.feature.feature.is_unsupported() {
                        bits[index / 64] |= 1 << (index % 64);
                    }
                }
                bits
            })
            .collect();
        Ok(Self {
            entries,
            runs,
            climates,
            bubbles: loader
                .blocks
                .default_state("minecraft:water")
                .zip(loader.blocks.default_state("minecraft:bubble_column"))
                .map(|(water, column)| (water, loader.blocks.with(column, "drag", "true"))),
            unsupported: loader.unsupported.borrow().clone(),
        })
    }

    /// The features that draw nothing here, with what is missing.
    pub fn unsupported(&self) -> &BTreeMap<String, String> {
        &self.unsupported
    }

    /// Number of placed features in the order.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Decorates the middle chunk of a region and returns what was written.
    pub fn decorate(&self, mut region: Region<'_>, world_seed: i64) -> Decoration {
        self.run(&mut region, world_seed, |_, _| {});
        region.finish()
    }

    /// Runs every feature the region's biomes call for, telling `after` each
    /// one that ran.
    fn run<'a>(
        &self,
        region: &mut Region<'a>,
        world_seed: i64,
        mut after: impl FnMut(&Entry, &Region<'a>),
    ) {
        let mut wanted = vec![0u64; self.entries.len().div_ceil(64)];
        for (present, runs) in region
            .biomes_present(self.runs.len())
            .iter()
            .zip(&self.runs)
        {
            if *present {
                wanted
                    .iter_mut()
                    .zip(runs)
                    .for_each(|(all, one)| *all |= one);
            }
        }
        let (x, z) = region.chunk();
        let (x, z) = (x * 16, z * 16);
        let mut random = DecorationRandom::new(world_seed);
        let decoration_seed = random.set_decoration_seed(world_seed, x, z);
        let ground = region.ground_range();
        let blur = Blur::new(world_seed);
        let mut scratch = ore::Scratch::default();
        let mut bubbles = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if wanted[index / 64] >> (index % 64) & 1 == 0 {
                continue;
            }
            random.set_feature_seed(decoration_seed, entry.ordinal, entry.step);
            let mut placer = Placer {
                region: &mut *region,
                random: &mut random,
                biomes: &entry.biomes,
                climates: &self.climates,
                ground,
                seed: world_seed,
                blur,
                scratch: &mut scratch,
                bubbles: &mut bubbles,
            };
            entry.feature.place(&mut placer, x, MIN_Y, z);
            after(entry, region);
        }
        if let Some((water, column)) = self.bubbles {
            for (x, mut y, z) in bubbles {
                while region.get(x, y, z) == water && region.set(x, y, z, column) {
                    y += 1;
                }
            }
        }
    }
}
