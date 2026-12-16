//! Tree decorators: what hangs on, lives in or lies under a grown tree.
//!
//! Why: vines, bee nests, cocoa, mushrooms, litter and podzol belong to one
//! tree and need its list of logs and leaves.
//! Done: beehive, leave vine, trunk vine, cocoa, alter ground, attached to
//! leaves, attached to logs, place on ground, shelf mushroom, pale moss and
//! creaking heart. Not done: bees inside the nests (they are block entity
//! data); unknown decorators are skipped. The official data gives the shelf
//! mushroom only a chance: here each log draws it once for one random side,
//! which matches how many pictures of poplars show.
//!
//! Sources: the official 26.3 tree features; minecraft.wiki `Tree
//! definition`, `Bee Nest`, `Cocoa Beans`, `Pale Garden`, `Shelf Mushroom`.

use serde_json::Value;

use super::super::provider::{
    IntProvider, Loader, StateProvider, direction, float_or, int_or, kind, need,
};
use super::foliage::within;
use super::growth::{Growth, NEIGHBOURS, Pos, SIDES, moved, opposite, random_side, shuffle};
use crate::vanilla::feature::HeightmapKind;
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::State;
use crate::worldgen::blocks::StateSet;

/// Vines below the first one of a hanging vine.
const VINE_LENGTH: i32 = 4;
/// Cocoa grows on this many of a trunk's lowest logs.
const COCOA_HEIGHT: i32 = 3;
/// Chance of cocoa on one side of a log of a tree that has cocoa.
const COCOA_SIDE: f32 = 0.25;
/// Half width of a patch of changed ground; its corners stay.
const GROUND_PATCH: i32 = 2;
/// Extra ground patches tried around a trunk.
const GROUND_TRIES: i32 = 5;
/// Chance that hanging moss ends at each block.
const MOSS_END: f32 = 0.5;

#[derive(Debug)]
pub enum Decorator {
    Beehive {
        chance: f32,
        nest: State,
    },
    LeafVine {
        chance: f32,
        vines: Vines,
    },
    TrunkVine(Vines),
    Cocoa {
        chance: f32,
        /// Pods by age and the side of the log they grow on.
        pods: [[State; 4]; 3],
    },
    AlterGround(StateProvider),
    AttachedToLeaves {
        chance: f32,
        exclusion: (i32, i32),
        empty: i32,
        block: StateProvider,
        directions: Vec<Pos>,
    },
    AttachedToLogs {
        chance: f32,
        block: StateProvider,
        directions: Vec<Pos>,
    },
    PlaceOnGround {
        tries: i32,
        radius: i32,
        height: i32,
        block: StateProvider,
    },
    ShelfMushroom {
        chance: f32,
        /// Small and large mushrooms by the side of the log they grow on.
        mushrooms: [[State; 4]; 2],
    },
    PaleMoss(Box<PaleMoss>),
    CreakingHeart {
        chance: f32,
        heart: State,
    },
}

/// The vine on each side of a block, named by where the vine is seen from
/// that block and attached back to it.
type Vines = [State; 4];

#[derive(Debug)]
pub struct PaleMoss {
    leaves: f32,
    trunk: f32,
    ground: f32,
    /// Hanging moss with more below it, and its tip.
    hanging: (State, State),
    patch: Option<MossPatch>,
}

/// The patch of moss a pale oak stands in, read from its own feature.
#[derive(Debug)]
struct MossPatch {
    ground: StateProvider,
    replaceable: StateSet,
    radius: IntProvider,
    vertical: i32,
    edge: f32,
    plants: f32,
    plant: StateProvider,
}

impl Decorator {
    /// The decorators under `key`, without the unknown ones.
    pub fn parse_list(value: &Value, key: &str, loader: &Loader<'_>) -> Result<Vec<Self>, String> {
        let Some(list) = value.get(key).and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        list.iter()
            .filter_map(|decorator| Self::parse(decorator, loader).transpose())
            .collect()
    }

    fn parse(value: &Value, loader: &Loader<'_>) -> Result<Option<Self>, String> {
        let blocks = loader.blocks;
        let chance = float_or(value, "probability", 0.0)?;
        let block = |name: &str| {
            blocks
                .default_state(name)
                .ok_or_else(|| format!("unknown block {name}"))
        };
        let provider = |key: &str| StateProvider::parse(need(value, key)?, loader);
        let directions = || {
            let list = need(value, "directions")?
                .as_array()
                .ok_or("no directions")?;
            let list: Vec<Pos> = list
                .iter()
                .map(|name| direction(name.as_str().unwrap_or_default()).map(offset))
                .collect::<Result<_, _>>()?;
            if list.is_empty() {
                return Err("no directions".to_owned());
            }
            Ok(list)
        };
        // States facing away from the log, by side.
        let facing = |state: State| SIDES.map(|side| blocks.with(state, "facing", side.name));
        let vines = || {
            let vine = block("minecraft:vine")?;
            let attached = |side| blocks.with(vine, SIDES[opposite(side)].name, "true");
            Ok::<_, String>([0, 1, 2, 3].map(attached))
        };
        Ok(Some(
            match kind(value).ok_or("decorator without a type")? {
                "beehive" => Self::Beehive {
                    chance,
                    nest: blocks.with(block("minecraft:bee_nest")?, "facing", "south"),
                },
                "leave_vine" => Self::LeafVine {
                    chance,
                    vines: vines()?,
                },
                "trunk_vine" => Self::TrunkVine(vines()?),
                "cocoa" => {
                    let pod = block("minecraft:cocoa")?;
                    Self::Cocoa {
                        chance,
                        pods: ["0", "1", "2"].map(|age| {
                            let away = facing(blocks.with(pod, "age", age));
                            // A pod faces the log it hangs from.
                            [0, 1, 2, 3].map(|side| away[opposite(side)])
                        }),
                    }
                }
                "alter_ground" => Self::AlterGround(provider("provider")?),
                "attached_to_leaves" => Self::AttachedToLeaves {
                    chance,
                    exclusion: (
                        int_or(value, "exclusion_radius_xz", 0)?,
                        int_or(value, "exclusion_radius_y", 0)?,
                    ),
                    empty: int_or(value, "required_empty_blocks", 1)?,
                    block: provider("block_provider")?,
                    directions: directions()?,
                },
                "attached_to_logs" => Self::AttachedToLogs {
                    chance,
                    block: provider("block_provider")?,
                    directions: directions()?,
                },
                "place_on_ground" => Self::PlaceOnGround {
                    tries: int_or(value, "tries", 128)?,
                    radius: int_or(value, "radius", 2)?,
                    height: int_or(value, "height", 1)?,
                    block: provider("block_state_provider")?,
                },
                "shelf_mushroom" => {
                    let mushroom = block("minecraft:shelf_mushroom")?;
                    Self::ShelfMushroom {
                        chance,
                        mushrooms: ["0", "1"].map(|age| facing(blocks.with(mushroom, "age", age))),
                    }
                }
                "pale_moss" => {
                    let moss = block("minecraft:pale_hanging_moss")?;
                    Self::PaleMoss(Box::new(PaleMoss {
                        leaves: float_or(value, "leaves_probability", 0.0)?,
                        trunk: float_or(value, "trunk_probability", 0.0)?,
                        ground: float_or(value, "ground_probability", 0.0)?,
                        hanging: (
                            blocks.with(moss, "tip", "false"),
                            blocks.with(moss, "tip", "true"),
                        ),
                        patch: MossPatch::load(loader)?,
                    }))
                }
                "creaking_heart" => {
                    let heart = block("minecraft:creaking_heart")?;
                    let heart = blocks.with(heart, "creaking_heart_state", "dormant");
                    Self::CreakingHeart {
                        chance,
                        heart: blocks.with(heart, "natural", "true"),
                    }
                }
                _ => return Ok(None),
            },
        ))
    }

    /// Decorates a tree whose logs and leaves are written and sorted.
    pub fn apply(&self, growth: &mut Growth<'_, '_>) {
        match self {
            Self::Beehive { chance, nest } => beehive(growth, *chance, *nest),
            Self::LeafVine { chance, vines } => {
                for leaf in 0..growth.leaves.len() {
                    let at = growth.leaves[leaf].0;
                    for (side, vine) in SIDES.into_iter().zip(*vines) {
                        let beside = moved(at, side.dx, 0, side.dz);
                        if growth.random.next_float() < *chance && growth.is_air(beside) {
                            hang_vine(growth, beside, vine);
                        }
                    }
                }
            }
            Self::TrunkVine(vines) => {
                for log in 0..growth.logs.len() {
                    let at = growth.logs[log];
                    for (side, vine) in SIDES.into_iter().zip(*vines) {
                        let beside = moved(at, side.dx, 0, side.dz);
                        if growth.random.next_int_bounded(3) > 0 && growth.is_air(beside) {
                            growth.set(beside, vine);
                        }
                    }
                }
            }
            Self::Cocoa { chance, pods } => cocoa(growth, *chance, pods),
            Self::AlterGround(soil) => alter_ground(growth, soil),
            Self::AttachedToLeaves {
                chance,
                exclusion,
                empty,
                block,
                directions,
            } => attach_to_leaves(growth, *chance, *exclusion, *empty, (block, directions)),
            Self::AttachedToLogs {
                chance,
                block,
                directions,
            } => {
                let mut logs = growth.logs.clone();
                shuffle(&mut logs, growth.random);
                for at in logs {
                    let (dx, dy, dz) = one_of(directions, growth.random);
                    let beside = moved(at, dx, dy, dz);
                    if growth.random.next_float() <= *chance
                        && growth.is_air(beside)
                        && let Some(state) = growth.sample(block, beside)
                    {
                        growth.set(beside, state);
                    }
                }
            }
            Self::PlaceOnGround {
                tries,
                radius,
                height,
                block,
            } => litter(growth, *tries, *radius, *height, block),
            Self::ShelfMushroom { chance, mushrooms } => shelves(growth, *chance, mushrooms),
            Self::PaleMoss(moss) => moss.apply(growth),
            Self::CreakingHeart { chance, heart } => {
                if growth.logs.is_empty() || growth.random.next_float() >= *chance {
                    return;
                }
                let mut logs = growth.logs.clone();
                shuffle(&mut logs, growth.random);
                let enclosed = |at: &Pos| {
                    NEIGHBOURS.iter().all(|&(dx, dy, dz)| {
                        let state = growth.get(moved(*at, dx, dy, dz));
                        growth.region.blocks.is_log(state)
                    })
                };
                if let Some(at) = logs.into_iter().find(enclosed) {
                    growth.set(at, *heart);
                }
            }
        }
    }
}

fn offset(direction: Direction) -> Pos {
    match direction {
        Direction::Down => (0, -1, 0),
        Direction::Up => (0, 1, 0),
        Direction::North => (0, 0, -1),
        Direction::South => (0, 0, 1),
        Direction::West => (-1, 0, 0),
        Direction::East => (1, 0, 0),
    }
}

/// An entry of a list that is never empty.
fn one_of(directions: &[Pos], random: &mut DecorationRandom) -> Pos {
    directions[random.next_int_bounded(directions.len() as i32) as usize]
}

/// The lowest logs, or the lowest roots of a tree on roots.
fn footprint(growth: &Growth<'_, '_>) -> Vec<Pos> {
    let lowest = |wood: &[Pos]| {
        let y = wood.first().map_or(0, |at| at.1);
        let count = wood.iter().take_while(|at| at.1 == y).count();
        wood[..count].to_vec()
    };
    if growth.roots.is_empty() {
        lowest(&growth.logs)
    } else {
        lowest(&growth.roots)
    }
}

/// A nest beside the trunk just under the leaves, its entrance southwards.
fn beehive(growth: &mut Growth<'_, '_>, chance: f32, nest: State) {
    if growth.random.next_float() >= chance {
        return;
    }
    let (Some(first), Some(last)) = (growth.logs.first(), growth.logs.last()) else {
        return;
    };
    let above_ground = first.1 + 1;
    let y = match growth.leaves.first() {
        Some((leaf, _)) => (leaf.1 - 1).max(above_ground),
        None => (above_ground + growth.random.next_int_bounded(3)).min(last.1),
    };
    let mut places: Vec<Pos> = growth
        .logs
        .iter()
        .filter(|log| log.1 == y)
        .flat_map(|&log| {
            // Never on the side away from the entrance.
            SIDES
                .into_iter()
                .filter(|side| side.name != "north")
                .map(move |side| moved(log, side.dx, 0, side.dz))
        })
        .collect();
    shuffle(&mut places, growth.random);
    let free = |at: &Pos| growth.is_air(*at) && growth.is_air(moved(*at, 0, 0, 1));
    if let Some(at) = places.into_iter().find(free) {
        growth.set(at, nest);
    }
}

fn hang_vine(growth: &mut Growth<'_, '_>, at: Pos, vine: State) {
    growth.set(at, vine);
    for down in 1..=VINE_LENGTH {
        let below = moved(at, 0, -down, 0);
        if !growth.is_air(below) {
            return;
        }
        growth.set(below, vine);
    }
}

fn cocoa(growth: &mut Growth<'_, '_>, chance: f32, pods: &[[State; 4]; 3]) {
    if growth.random.next_float() >= chance {
        return;
    }
    let Some(ground) = growth.logs.first().map(|log| log.1) else {
        return;
    };
    let low = growth
        .logs
        .iter()
        .take_while(|log| log.1 < ground + COCOA_HEIGHT)
        .count();
    for log in 0..low {
        let at = growth.logs[log];
        for side in 0..SIDES.len() {
            if growth.random.next_float() > COCOA_SIDE {
                continue;
            }
            let beside = moved(at, SIDES[side].dx, 0, SIDES[side].dz);
            if growth.is_air(beside) {
                let age = growth.random.next_int_bounded(pods.len() as i32) as usize;
                growth.set(beside, pods[age][side]);
            }
        }
    }
}

/// Podzol around the giant spruces: four patches at the trunk's corners and
/// some further out.
fn alter_ground(growth: &mut Growth<'_, '_>, soil: &StateProvider) {
    for at in footprint(growth) {
        for (dx, dz) in [(-1, -1), (2, -1), (-1, 2), (2, 2)] {
            ground_patch(growth, moved(at, dx, 0, dz), soil);
        }
        for _ in 0..GROUND_TRIES {
            // An 8x8 square around the trunk, of which only the rim counts.
            let cell = growth.random.next_int_bounded(64);
            let (x, z) = (cell % 8, cell / 8);
            if x == 0 || x == 7 || z == 0 || z == 7 {
                ground_patch(growth, moved(at, x - 3, 0, z - 3), soil);
            }
        }
    }
}

fn ground_patch(growth: &mut Growth<'_, '_>, at: Pos, soil: &StateProvider) {
    for dx in -GROUND_PATCH..=GROUND_PATCH {
        for dz in -GROUND_PATCH..=GROUND_PATCH {
            if dx.abs() == GROUND_PATCH && dz.abs() == GROUND_PATCH {
                continue;
            }
            for dy in (-3..=2).rev() {
                let here = moved(at, dx, dy, dz);
                if let Some(state) = growth.sample(soil, here) {
                    growth.set(here, state);
                    break;
                }
                if dy < 0 && !growth.is_air(here) {
                    break;
                }
            }
        }
    }
}

fn attach_to_leaves(
    growth: &mut Growth<'_, '_>,
    chance: f32,
    (around, above): (i32, i32),
    empty: i32,
    (block, directions): (&StateProvider, &[Pos]),
) {
    let mut leaves: Vec<Pos> = growth.leaves.iter().map(|(at, _)| *at).collect();
    shuffle(&mut leaves, growth.random);
    let mut placed: Vec<Pos> = Vec::new();
    for leaf in leaves {
        let (dx, dy, dz) = one_of(directions, growth.random);
        let at = moved(leaf, dx, dy, dz);
        let crowded = placed.iter().any(|other| {
            (at.0 - other.0).abs() <= around
                && (at.2 - other.2).abs() <= around
                && (at.1 - other.1).abs() <= above
        });
        if crowded || growth.random.next_float() >= chance {
            continue;
        }
        let open = (1..=empty).all(|n| growth.is_air(moved(leaf, dx * n, dy * n, dz * n)));
        if open && let Some(state) = growth.sample(block, at) {
            growth.set(at, state);
            placed.push(at);
        }
    }
}

/// Leaf litter on the ground around the trunk.
fn litter(
    growth: &mut Growth<'_, '_>,
    tries: i32,
    radius: i32,
    height: i32,
    block: &StateProvider,
) {
    let feet = footprint(growth);
    let Some(&first) = feet.first() else {
        return;
    };
    let (mut low, mut high) = (first, first);
    for at in feet {
        low = (low.0.min(at.0), low.1, low.2.min(at.2));
        high = (high.0.max(at.0), high.1, high.2.max(at.2));
    }
    let low = moved(low, -radius, -height, -radius);
    let high = moved(high, radius, height, radius);
    for _ in 0..tries {
        let ground = within(growth.random, low, high);
        let above = moved(ground, 0, 1, 0);
        let state = growth.get(above);
        let blocks = growth.region.blocks;
        let open = blocks.is_air(state) || growth.rules.vines.contains(state);
        if !open || !blocks.is_opaque(growth.get(ground)) {
            continue;
        }
        let kind = HeightmapKind::MotionBlockingNoLeaves;
        if growth.region.height(kind, above.0, above.2) <= above.1
            && let Some(state) = growth.sample(block, above)
        {
            growth.set(above, state);
        }
    }
}

fn shelves(growth: &mut Growth<'_, '_>, chance: f32, mushrooms: &[[State; 4]; 2]) {
    for log in 0..growth.logs.len() {
        if growth.random.next_float() >= chance {
            continue;
        }
        let at = growth.logs[log];
        let side = random_side(growth.random);
        let large = usize::from(growth.random.next_bool());
        let state = growth.get(at);
        let axis = growth.region.blocks.property(state, "axis");
        let beside = moved(at, SIDES[side].dx, 0, SIDES[side].dz);
        // Mushrooms grow on bark, not on the cut ends of a lying log.
        if axis != Some(SIDES[side].axis) && growth.is_air(beside) {
            growth.set(beside, mushrooms[large][side]);
        }
    }
}

impl PaleMoss {
    fn apply(&self, growth: &mut Growth<'_, '_>) {
        let Some(&foot) = growth.logs.first() else {
            return;
        };
        if growth.random.next_float() < self.ground
            && let Some(patch) = &self.patch
        {
            patch.place(growth, foot);
        }
        for log in 0..growth.logs.len() {
            if growth.random.next_float() < self.trunk {
                self.hang(growth, growth.logs[log]);
            }
        }
        for leaf in 0..growth.leaves.len() {
            if growth.random.next_float() < self.leaves {
                self.hang(growth, growth.leaves[leaf].0);
            }
        }
    }

    /// Moss below a block, each piece as likely the last as not.
    fn hang(&self, growth: &mut Growth<'_, '_>, from: Pos) {
        let mut at = moved(from, 0, -1, 0);
        if !growth.is_air(at) {
            return;
        }
        loop {
            let below = moved(at, 0, -1, 0);
            if !growth.is_air(below) || growth.random.next_float() < MOSS_END {
                growth.set(at, self.hanging.1);
                return;
            }
            growth.set(at, self.hanging.0);
            at = below;
        }
    }
}

impl MossPatch {
    /// Reads `pale_moss_patch`; none when the data has no such patch.
    fn load(loader: &Loader<'_>) -> Result<Option<Self>, String> {
        let Ok(patch) = loader.document("feature", "minecraft:pale_moss_patch") else {
            return Ok(None);
        };
        let Ok(plants) = loader.document("feature", "minecraft:pale_moss_vegetation") else {
            return Ok(None);
        };
        Ok(Some(Self {
            ground: StateProvider::parse(need(&patch, "ground_state")?, loader)?,
            replaceable: loader.blocks.holder_set(need(&patch, "replaceable")?),
            radius: IntProvider::parse(need(&patch, "xz_radius")?)?,
            vertical: int_or(&patch, "vertical_range", 5)?,
            edge: float_or(&patch, "extra_edge_column_chance", 0.0)?,
            plants: float_or(&patch, "vegetation_chance", 0.0)?,
            plant: StateProvider::parse(need(&plants, "to_place")?, loader)?,
        }))
    }

    fn place(&self, growth: &mut Growth<'_, '_>, at: Pos) {
        let reach_x = self.radius.sample(growth.random) + 1;
        let reach_z = self.radius.sample(growth.random) + 1;
        for dx in -reach_x..=reach_x {
            for dz in -reach_z..=reach_z {
                let (side_x, side_z) = (dx.abs() == reach_x, dz.abs() == reach_z);
                if side_x && side_z {
                    continue;
                }
                if (side_x || side_z) && growth.random.next_float() > self.edge {
                    continue;
                }
                let column = moved(at, dx, 0, dz);
                let floor = (-self.vertical..self.vertical).rev().find(|&dy| {
                    let ground = growth.get(moved(column, 0, dy, 0));
                    self.replaceable.contains(ground) && growth.is_air(moved(column, 0, dy + 1, 0))
                });
                let Some(dy) = floor else {
                    continue;
                };
                let ground = moved(column, 0, dy, 0);
                if let Some(state) = growth.sample(&self.ground, ground) {
                    growth.set(ground, state);
                }
                if growth.random.next_float() < self.plants {
                    self.plant(growth, moved(ground, 0, 1, 0));
                }
            }
        }
    }

    fn plant(&self, growth: &mut Growth<'_, '_>, at: Pos) {
        let Some(state) = growth.sample(&self.plant, at) else {
            return;
        };
        let blocks = growth.region.blocks;
        // Only two-block plants have halves; their upper one needs room.
        if blocks.property(state, "half").is_some() {
            let above = moved(at, 0, 1, 0);
            if !growth.is_air(above) {
                return;
            }
            growth.set(above, blocks.with(state, "half", "upper"));
        }
        growth.set(at, state);
    }
}
