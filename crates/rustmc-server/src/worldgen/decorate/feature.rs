//! Configured features: what is drawn at a position, and choosing among them.
//!
//! Why: one enum over every feature type keeps dispatch a jump and lets a
//! type this runtime does not know become a visible `Unsupported` that draws
//! nothing instead of a guess.
//! Done: every type the Overworld biomes name except those listed next.
//! Not done: `fossil` and `template`, which need the game's structure files;
//! a sequence or overlay containing one is left out whole.
//!
//! Sources: the official 26.3 data files; minecraft.wiki `Configured
//! feature`, `Java Edition 26.2` (sequence), `Java Edition 26.3` (overlay).

use std::sync::Arc;

use serde_json::Value;

use super::basic::{BlockBlob, BlockColumn, Disk, SimpleBlock, Spring};
use super::cave::{MultifaceGrowth, UnderwaterMagma, Vines};
use super::dripstone::{LargeDripstone, Speleothem, SpeleothemCluster};
use super::frost::{BlueIce, FreezeTopLayer, IceSpike, Iceberg};
use super::growth::{Bamboo, Coral, HugeMushroom};
use super::hollow::{Geode, Lake, MonsterRoom};
use super::ore::{self, Ore};
use super::patch::{RootSystem, VegetationPatch};
use super::placement::Placed;
use super::provider::{Loader, MAX_DEPTH, float_or, int_or, kind, need, pick, weighted};
use super::sculk::SculkPatch;
use super::tree::{FallenTree, Tree};
use crate::vanilla::random::DecorationRandom;
use crate::worldgen::Region;
use crate::worldgen::biomes::Blur;

/// A block position.
pub type Pos = (i32, i32, i32);

/// The temperature facts of a biome.
#[derive(Debug, Clone, Copy, Default)]
pub struct Climate {
    pub temperature: f32,
    /// The `frozen` modifier: patches of warmer water.
    pub frozen: bool,
    pub precipitation: bool,
}

/// What a feature works with while it is drawn.
pub struct Placer<'r, 'w> {
    pub region: &'r mut Region<'w>,
    pub random: &'r mut DecorationRandom,
    /// Which biomes list the placed feature being run, by biome number.
    pub biomes: &'r [bool],
    /// Every biome's climate, by biome number.
    pub climates: &'r [Climate],
    /// The lowest and highest ground of the region, as the terrain left it.
    pub ground: (i32, i32),
    pub seed: i64,
    pub blur: Blur,
    pub scratch: &'r mut ore::Scratch,
    /// Magma placed under water, where bubbles rise once all else is placed.
    pub bubbles: &'r mut Vec<Pos>,
}

impl Placer<'_, '_> {
    /// The biome number a block takes, with the blur at biome borders.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        // The blur picks one of eight cells. Away from borders they agree.
        let (near, far) = ((x - 2, y - 2, z - 2), (x + 2, y + 2, z + 2));
        let first = self.region.biome(near.0, near.1, near.2);
        let mut corners = (1..8).map(|corner| {
            let pick = |bit: i32, near: i32, far: i32| if corner & bit != 0 { far } else { near };
            self.region.biome(
                pick(1, near.0, far.0),
                pick(2, near.1, far.1),
                pick(4, near.2, far.2),
            )
        });
        if first.is_some() && corners.all(|corner| corner == first) {
            return first;
        }
        let (cx, cy, cz) = self.blur.cell(x, y, z);
        self.region
            .biome(cx << 2, cy << 2, cz << 2)
            .or_else(|| self.region.biome(x, y, z))
    }
}

/// A configured feature.
#[derive(Debug)]
pub enum Feature {
    Ore(Ore),
    SimpleBlock(SimpleBlock),
    Disk(Disk),
    Spring(Spring),
    BlockColumn(BlockColumn),
    BlockBlob(BlockBlob),
    /// The first entry whose chance comes up, else the default.
    RandomSelector {
        entries: Vec<(f32, Placed)>,
        default: Box<Placed>,
    },
    SimpleRandomSelector(Vec<Placed>),
    WeightedRandomSelector {
        entries: Vec<(Placed, i32)>,
        total: i32,
    },
    RandomBoolean {
        yes: Box<Placed>,
        no: Box<Placed>,
    },
    /// In order, ending at the first one that places nothing.
    Sequence(Vec<Placed>),
    /// All of them, whatever the others do.
    Overlay(Vec<Placed>),
    /// The older scatter: tries, horizontal and vertical spread.
    RandomPatch {
        tries: i32,
        spread: (i32, i32),
        feature: Box<Placed>,
    },
    VegetationPatch(Box<VegetationPatch>),
    RootSystem(Box<RootSystem>),
    Vines(Vines),
    MultifaceGrowth(MultifaceGrowth),
    UnderwaterMagma(UnderwaterMagma),
    SculkPatch(Box<SculkPatch>),
    Speleothem(Speleothem),
    SpeleothemCluster(Box<SpeleothemCluster>),
    LargeDripstone(Box<LargeDripstone>),
    Lake(Box<Lake>),
    Geode(Box<Geode>),
    MonsterRoom(MonsterRoom),
    FreezeTopLayer(FreezeTopLayer),
    Iceberg(Iceberg),
    BlueIce(BlueIce),
    IceSpike(Box<IceSpike>),
    HugeMushroom(Box<HugeMushroom>),
    Bamboo(Box<Bamboo>),
    Coral(Coral),
    Tree(Box<Tree>),
    FallenTree(Box<FallenTree>),
    NoOp,
    /// A type or field this runtime does not know; it draws nothing.
    Unsupported(String),
}

impl Feature {
    /// The feature named by id or written inline. Anything unreadable is
    /// recorded in the loader and draws nothing.
    pub fn load(value: &Value, loader: &Loader<'_>) -> Arc<Self> {
        if loader.depth.get() > MAX_DEPTH {
            return Self::unsupported("feature nesting", "too deep".to_owned(), loader);
        }
        let Some(id) = value.as_str() else {
            loader.depth.set(loader.depth.get() + 1);
            let parsed = Self::parse(value, loader);
            loader.depth.set(loader.depth.get() - 1);
            return match parsed {
                Ok(feature) => Arc::new(feature),
                Err(reason) => {
                    let name = format!("inline {}", kind(value).unwrap_or("feature"));
                    Self::unsupported(&name, reason, loader)
                }
            };
        };
        if let Some(known) = loader.features.borrow().get(id) {
            return Arc::clone(known);
        }
        loader.depth.set(loader.depth.get() + 1);
        let parsed = loader
            .document("feature", id)
            .and_then(|document| Self::parse(&document, loader));
        loader.depth.set(loader.depth.get() - 1);
        let feature = match parsed {
            Ok(feature) => Arc::new(feature),
            Err(reason) => Self::unsupported(id, reason, loader),
        };
        loader
            .features
            .borrow_mut()
            .insert(id.to_owned(), Arc::clone(&feature));
        feature
    }

    pub fn unsupported(name: &str, reason: String, loader: &Loader<'_>) -> Arc<Self> {
        loader
            .unsupported
            .borrow_mut()
            .insert(name.to_owned(), reason.clone());
        Arc::new(Self::Unsupported(reason))
    }

    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported(_))
    }

    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let placed =
            |key: &str| Ok::<_, String>(Box::new(Placed::parse(need(value, key)?, loader)));
        let list = || -> Result<Vec<Placed>, String> {
            let features: Vec<Placed> = need(value, "features")?
                .as_array()
                .ok_or("features is not a list")?
                .iter()
                .map(|entry| Placed::parse(entry, loader))
                .collect();
            if features.is_empty() {
                return Err("no features".to_owned());
            }
            Ok(features)
        };
        // Half of a composed shape would look broken, so it is all or none.
        let whole = || {
            let features = list()?;
            for part in &features {
                if let Self::Unsupported(reason) = &*part.feature {
                    return Err(format!("a part of it: {reason}"));
                }
            }
            Ok(features)
        };
        Ok(match kind(value).ok_or("feature without a type")? {
            "ore" => Self::Ore(Ore::parse(value, loader)?),
            "simple_block" => Self::SimpleBlock(SimpleBlock::parse(value, loader)?),
            "disk" => Self::Disk(Disk::parse(value, loader)?),
            "spring_feature" => Self::Spring(Spring::parse(value, loader)?),
            "block_column" => Self::BlockColumn(BlockColumn::parse(value, loader)?),
            "block_blob" => Self::BlockBlob(BlockBlob::parse(value, loader)?),
            "random_selector" => {
                let mut entries = Vec::new();
                for entry in need(value, "features")?
                    .as_array()
                    .ok_or("features is not a list")?
                {
                    entries.push((
                        float_or(entry, "chance", 0.0)?,
                        Placed::parse(need(entry, "feature")?, loader),
                    ));
                }
                Self::RandomSelector {
                    entries,
                    default: placed("default")?,
                }
            }
            "simple_random_selector" => Self::SimpleRandomSelector(list()?),
            "weighted_random_selector" => {
                let (entries, total) =
                    weighted(value, "features", |data| Ok(Placed::parse(data, loader)))?;
                Self::WeightedRandomSelector { entries, total }
            }
            "random_boolean_selector" => Self::RandomBoolean {
                yes: placed("feature_true")?,
                no: placed("feature_false")?,
            },
            "sequence" => Self::Sequence(whole()?),
            "overlay" => Self::Overlay(whole()?),
            "random_patch" | "flower" | "no_bonemeal_flower" => Self::RandomPatch {
                tries: int_or(value, "tries", 128)?,
                spread: (
                    int_or(value, "xz_spread", 7)?.max(0),
                    int_or(value, "y_spread", 3)?.max(0),
                ),
                feature: placed("feature")?,
            },
            "vegetation_patch" => {
                Self::VegetationPatch(Box::new(VegetationPatch::parse(value, loader, false)?))
            }
            "waterlogged_vegetation_patch" => {
                Self::VegetationPatch(Box::new(VegetationPatch::parse(value, loader, true)?))
            }
            "root_system" => Self::RootSystem(Box::new(RootSystem::parse(value, loader)?)),
            "vines" => Self::Vines(Vines::new(loader)?),
            "multiface_growth" => Self::MultifaceGrowth(MultifaceGrowth::parse(value, loader)?),
            "underwater_magma" => Self::UnderwaterMagma(UnderwaterMagma::parse(value, loader)?),
            "sculk_patch" => Self::SculkPatch(Box::new(SculkPatch::parse(value, loader)?)),
            "speleothem" => Self::Speleothem(Speleothem::parse(value, loader)?),
            "speleothem_cluster" => {
                Self::SpeleothemCluster(Box::new(SpeleothemCluster::parse(value, loader)?))
            }
            "large_dripstone" => {
                Self::LargeDripstone(Box::new(LargeDripstone::parse(value, loader)?))
            }
            "lake" => Self::Lake(Box::new(Lake::parse(value, loader)?)),
            "geode" => Self::Geode(Box::new(Geode::parse(value, loader)?)),
            "monster_room" => Self::MonsterRoom(MonsterRoom::new(loader)?),
            "freeze_top_layer" => Self::FreezeTopLayer(FreezeTopLayer::new(loader)?),
            "iceberg" => Self::Iceberg(Iceberg::parse(value, loader)?),
            "blue_ice" => Self::BlueIce(BlueIce::new(loader)?),
            "spike" => Self::IceSpike(Box::new(IceSpike::parse(value, loader)?)),
            "huge_brown_mushroom" => {
                Self::HugeMushroom(Box::new(HugeMushroom::parse(value, loader, true)?))
            }
            "huge_red_mushroom" => {
                Self::HugeMushroom(Box::new(HugeMushroom::parse(value, loader, false)?))
            }
            "bamboo" => Self::Bamboo(Box::new(Bamboo::parse(value, loader)?)),
            "coral_tree" => Self::Coral(Coral::Tree(placed("feature")?)),
            "coral_claw" => Self::Coral(Coral::Claw(placed("feature")?)),
            "tree" => Self::Tree(Box::new(Tree::parse(value, loader)?)),
            "fallen_tree" => Self::FallenTree(Box::new(FallenTree::parse(value, loader)?)),
            "no_op" => Self::NoOp,
            other => return Err(format!("feature type {other}")),
        })
    }

    /// Draws the feature; false when it placed nothing.
    pub fn place(&self, placer: &mut Placer<'_, '_>, x: i32, y: i32, z: i32) -> bool {
        let at = (x, y, z);
        match self {
            Self::Ore(ore) => ore.place(placer, x, y, z),
            Self::SimpleBlock(block) => block.place(placer, at),
            Self::Disk(disk) => disk.place(placer, at),
            Self::Spring(spring) => spring.place(placer, at),
            Self::BlockColumn(column) => column.place(placer, at),
            Self::BlockBlob(blob) => blob.place(placer, at),
            Self::RandomSelector { entries, default } => {
                for (chance, feature) in entries {
                    if placer.random.next_float() < *chance {
                        return feature.place(placer, x, y, z);
                    }
                }
                default.place(placer, x, y, z)
            }
            Self::SimpleRandomSelector(features) => {
                let index = placer.random.next_int_bounded(features.len().max(1) as i32);
                features
                    .get(index as usize)
                    .is_some_and(|feature| feature.place(placer, x, y, z))
            }
            Self::WeightedRandomSelector { entries, total } => pick(entries, *total, placer.random)
                .is_some_and(|feature| feature.place(placer, x, y, z)),
            Self::RandomBoolean { yes, no } => {
                let feature = if placer.random.next_bool() { yes } else { no };
                feature.place(placer, x, y, z)
            }
            Self::Sequence(features) => features
                .iter()
                .all(|feature| feature.place(placer, x, y, z)),
            Self::Overlay(features) => features
                .iter()
                .fold(false, |any, feature| feature.place(placer, x, y, z) | any),
            Self::RandomPatch {
                tries,
                spread,
                feature,
            } => {
                let mut any = false;
                for _ in 0..*tries {
                    let mut axis = |spread: i32| {
                        placer.random.next_int_bounded(spread + 1)
                            + placer.random.next_int_bounded(spread + 1)
                            - spread
                    };
                    let (dx, dy, dz) = (axis(spread.0), axis(spread.1), axis(spread.0));
                    any |= feature.place(placer, x + dx, y + dy, z + dz);
                }
                any
            }
            Self::VegetationPatch(patch) => patch.place(placer, at),
            Self::RootSystem(roots) => roots.place(placer, at),
            Self::Vines(vines) => vines.place(placer, at),
            Self::MultifaceGrowth(growth) => growth.place(placer, at),
            Self::UnderwaterMagma(magma) => magma.place(placer, at),
            Self::SculkPatch(patch) => patch.place(placer, at),
            Self::Speleothem(spike) => spike.place(placer, at),
            Self::SpeleothemCluster(cluster) => cluster.place(placer, at),
            Self::LargeDripstone(dripstone) => dripstone.place(placer, at),
            Self::Lake(lake) => lake.place(placer, at),
            Self::Geode(geode) => geode.place(placer, at),
            Self::MonsterRoom(room) => room.place(placer, at),
            Self::FreezeTopLayer(frost) => frost.place(placer, at),
            Self::Iceberg(iceberg) => iceberg.place(placer, at),
            Self::BlueIce(ice) => ice.place(placer, at),
            Self::IceSpike(spike) => spike.place(placer, at),
            Self::HugeMushroom(mushroom) => mushroom.place(placer, at),
            Self::Bamboo(bamboo) => bamboo.place(placer, at),
            Self::Coral(coral) => coral.place(placer, at),
            Self::Tree(tree) => tree.place(placer.region, placer.random, x, y, z),
            Self::FallenTree(tree) => tree.place(placer.region, placer.random, x, y, z),
            Self::NoOp => true,
            Self::Unsupported(_) => false,
        }
    }
}
