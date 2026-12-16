//! Where plants and other fragile blocks can live, and how they are written.
//!
//! Why: `would_survive` and `simple_block` both need the ground rule of the
//! state they place. The rule of every state is looked up once at load, so a
//! check is one table read plus the neighbours the rule names.
//! Done: the plants, saplings, mushrooms, corals, hanging and attached blocks
//! the Overworld places; two-block plants; waterlogging of what is placed in
//! water; the side growth of pale moss carpets. Not done: light levels, so
//! mushrooms count every place as bright, as official worlds suggest.
//!
//! Sources: the official 26.3 block tags; minecraft.wiki `Flower`, `Sapling`,
//! `Sugar Cane`, `Cactus`, `Dead Bush`, `Seagrass`, `Kelp`, `Lily Pad`,
//! `Dripleaf`, `Coral`, `Sea Pickle`, `Spore Blossom`, `Hanging Roots`,
//! `Pale Moss Carpet`, `Leaf Litter`, `Mushroom`, `Bamboo`, `Snow`.

use super::provider::direction;
use crate::vanilla::random::DecorationRandom;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::{BlockTable, Region, State};

/// The four horizontal neighbours.
pub const SIDES: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
/// Their names, in the same order.
pub const SIDE_NAMES: [&str; 4] = ["north", "east", "south", "west"];

/// What a state needs around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    Nothing,
    /// A block below that is in the set with this index.
    Soil(u8),
    SugarCane,
    Cactus,
    /// A cactus or any sturdy block below.
    CactusFlower,
    /// A sturdy block below that is not in the set with this index.
    SeaFloor(u8),
    Kelp,
    LilyPad,
    /// A sturdy top face below.
    Floor,
    /// Anything but air below.
    AnyFloor,
    /// A sturdy block above.
    Ceiling,
    /// A sturdy block on the side the block faces away from.
    Wall(Direction),
    SmallDripleaf,
    BigDripleaf,
    Mushroom,
    SnowLayer,
}

/// How a state is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    One,
    /// Lower and upper half; the upper half needs air above.
    Double,
    /// Lower and upper half inside water.
    DoubleInWater,
    MossCarpet,
}

/// Soil sets by index of [`Needs::Soil`].
const SOILS: [&str; 10] = [
    "minecraft:supports_vegetation",
    "minecraft:supports_dry_vegetation",
    "minecraft:supports_azalea",
    "minecraft:supports_mangrove_propagule",
    "minecraft:supports_bamboo",
    "minecraft:cannot_support_seagrass",
    "minecraft:cannot_support_kelp",
    "minecraft:supports_sugar_cane",
    "minecraft:supports_cactus",
    "minecraft:supports_wither_rose",
];
const VEGETATION: u8 = 0;
const DRY: u8 = 1;
const AZALEA: u8 = 2;
const PROPAGULE: u8 = 3;
const BAMBOO: u8 = 4;
const NOT_SEAGRASS: u8 = 5;
const NOT_KELP: u8 = 6;
const SUGAR_CANE: u8 = 7;
const CACTUS: u8 = 8;
const WITHER_ROSE: u8 = 9;

const VEGETATION_PLANTS: [&str; 36] = [
    "allium",
    "azure_bluet",
    "blue_orchid",
    "bush",
    "closed_eyeblossom",
    "open_eyeblossom",
    "cornflower",
    "dandelion",
    "golden_dandelion",
    "fern",
    "firefly_bush",
    "lily_of_the_valley",
    "orange_tulip",
    "oxeye_daisy",
    "pink_petals",
    "pink_tulip",
    "poppy",
    "red_shrub",
    "red_tulip",
    "short_grass",
    "sweet_berry_bush",
    "torchflower",
    "white_tulip",
    "wildflowers",
    "large_fern",
    "lilac",
    "peony",
    "rose_bush",
    "sunflower",
    "tall_grass",
    "oak_sapling",
    "spruce_sapling",
    "birch_sapling",
    "jungle_sapling",
    "acacia_sapling",
    "cherry_sapling",
];

const DOUBLE_PLANTS: [&str; 8] = [
    "large_fern",
    "lilac",
    "peony",
    "rose_bush",
    "sunflower",
    "tall_grass",
    "small_dripleaf",
    "pitcher_plant",
];

/// Full cubes that let light through yet carry other blocks.
fn clear_full_cube(name: &str) -> bool {
    matches!(
        name,
        "ice" | "frosted_ice" | "slime_block" | "spawner" | "mangrove_roots"
    ) || (name.ends_with("glass") && !name.ends_with("pane"))
}

/// The ground rules of every block state.
#[derive(Debug)]
pub struct Plants {
    needs: Vec<Needs>,
    shapes: Vec<Shape>,
    soils: Vec<StateSet>,
    sturdy: StateSet,
    /// The same state holding water.
    wet: Vec<State>,
    /// The upper half of a two-block plant.
    upper: Vec<State>,
    sugar_cane: StateSet,
    cactus: StateSet,
    kelp: StateSet,
    /// Counts as water next to sugar cane.
    cane_water: StateSet,
    lily_pad: StateSet,
    small_dripleaf: StateSet,
    big_dripleaf: StateSet,
    mushroom: StateSet,
    no_snow: StateSet,
    snow_anyway: StateSet,
}

impl Plants {
    pub fn new(blocks: &BlockTable) -> Self {
        let count = blocks.len();
        let mut sturdy = blocks.states_of(&[]);
        let mut needs = Vec::with_capacity(count);
        let mut shapes = Vec::with_capacity(count);
        let mut wet = Vec::with_capacity(count);
        let mut upper = Vec::with_capacity(count);
        for state in 0..count as State {
            let full = blocks.name(state);
            let name = full.strip_prefix("minecraft:").unwrap_or(full);
            needs.push(needs_of(blocks, state, name));
            shapes.push(match name {
                "tall_seagrass" => Shape::DoubleInWater,
                "pale_moss_carpet" => Shape::MossCarpet,
                _ if DOUBLE_PLANTS.contains(&name) => Shape::Double,
                _ => Shape::One,
            });
            wet.push(blocks.with(state, "waterlogged", "true"));
            upper.push(blocks.with(state, "half", "upper"));
            if blocks.is_opaque(state) || clear_full_cube(name) {
                sturdy.insert(state);
            }
        }
        Self {
            needs,
            shapes,
            soils: SOILS.iter().map(|tag| blocks.tag(tag)).collect(),
            sturdy,
            wet,
            upper,
            sugar_cane: blocks.states_of(&["minecraft:sugar_cane"]),
            cactus: blocks.states_of(&["minecraft:cactus"]),
            kelp: blocks.states_of(&["minecraft:kelp", "minecraft:kelp_plant"]),
            cane_water: blocks.tag("minecraft:supports_sugar_cane_adjacently"),
            lily_pad: blocks.tag("minecraft:supports_lily_pad"),
            small_dripleaf: blocks.tag("minecraft:supports_small_dripleaf"),
            big_dripleaf: blocks.holder_set(&serde_json::json!([
                "#minecraft:supports_big_dripleaf",
                "minecraft:big_dripleaf",
                "minecraft:big_dripleaf_stem"
            ])),
            mushroom: blocks.tag("minecraft:overrides_mushroom_light_requirement"),
            no_snow: blocks.tag("minecraft:cannot_support_snow_layer"),
            snow_anyway: blocks.tag("minecraft:support_override_snow_layer"),
        }
    }

    /// Whether a block has full faces other blocks can stand on or hang from.
    #[inline]
    pub fn is_sturdy(&self, state: State) -> bool {
        self.sturdy.contains(state)
    }

    /// The state as it looks in water; unchanged when it cannot hold water.
    #[inline]
    pub fn in_water(&self, state: State) -> State {
        self.wet.get(usize::from(state)).copied().unwrap_or(state)
    }

    /// Whether a state could stay at a position.
    pub fn survives(&self, region: &Region<'_>, state: State, x: i32, y: i32, z: i32) -> bool {
        let blocks = region.blocks;
        let below = || region.get(x, y - 1, z);
        let soil = |set: u8, state: State| {
            self.soils
                .get(usize::from(set))
                .is_some_and(|set| set.contains(state))
        };
        match self.needs.get(usize::from(state)).copied() {
            None | Some(Needs::Nothing) => true,
            Some(Needs::Soil(set)) => soil(set, below()),
            Some(Needs::SugarCane) => {
                let ground = below();
                self.sugar_cane.contains(ground)
                    || soil(SUGAR_CANE, ground)
                        && SIDES.iter().any(|(dx, dz)| {
                            let side = region.get(x + dx, y - 1, z + dz);
                            blocks.has_water(side) || self.cane_water.contains(side)
                        })
            }
            Some(Needs::Cactus) => {
                let ground = below();
                (self.cactus.contains(ground) || soil(CACTUS, ground))
                    && !blocks.has_fluid(region.get(x, y + 1, z))
                    && !SIDES.iter().any(|(dx, dz)| {
                        let side = region.get(x + dx, y, z + dz);
                        blocks.is_solid(side) || blocks.has_lava(side)
                    })
            }
            Some(Needs::CactusFlower) => {
                let ground = below();
                self.cactus.contains(ground) || blocks.is_solid(ground)
            }
            Some(Needs::SeaFloor(set)) => {
                let ground = below();
                self.sturdy.contains(ground) && !soil(set, ground)
            }
            Some(Needs::Kelp) => {
                let ground = below();
                self.kelp.contains(ground)
                    || self.sturdy.contains(ground) && !soil(NOT_KELP, ground)
            }
            Some(Needs::LilyPad) => {
                let ground = below();
                (blocks.has_water(ground) || self.lily_pad.contains(ground))
                    && !blocks.has_fluid(region.get(x, y, z))
            }
            Some(Needs::Floor) => self.sturdy.contains(below()),
            Some(Needs::AnyFloor) => !blocks.is_air(below()),
            Some(Needs::Ceiling) => {
                self.sturdy.contains(region.get(x, y + 1, z))
                    && !blocks.is_liquid(region.get(x, y, z))
            }
            Some(Needs::Wall(facing)) => {
                let (dx, dy, dz) = facing.unit_vector();
                self.sturdy.contains(region.get(x - dx, y - dy, z - dz))
            }
            Some(Needs::SmallDripleaf) => {
                let ground = below();
                self.small_dripleaf.contains(ground)
                    || soil(VEGETATION, ground) && blocks.has_water(region.get(x, y, z))
            }
            Some(Needs::BigDripleaf) => self.big_dripleaf.contains(below()),
            Some(Needs::Mushroom) => {
                // Places count as bright until light exists.
                self.mushroom.contains(below())
            }
            Some(Needs::SnowLayer) => {
                let ground = below();
                !self.no_snow.contains(ground)
                    && (self.snow_anyway.contains(ground) || self.sturdy.contains(ground))
            }
        }
    }

    /// Writes a state where it survives, with its other half when it has one.
    /// Returns false when it cannot live there.
    pub fn place(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        state: State,
        (x, y, z): (i32, i32, i32),
    ) -> bool {
        if !self.survives(region, state, x, y, z) {
            return false;
        }
        let at = usize::from(state);
        match self.shapes.get(at) {
            Some(Shape::Double) => {
                if !region.blocks.is_air(region.get(x, y + 1, z)) {
                    return false;
                }
                let lower = if region.blocks.has_water(region.get(x, y, z)) {
                    self.in_water(state)
                } else {
                    state
                };
                region.set(x, y, z, lower);
                region.set(x, y + 1, z, self.upper[at]);
            }
            Some(Shape::DoubleInWater) => {
                if !region.blocks.has_water(region.get(x, y + 1, z)) {
                    return false;
                }
                region.set(x, y, z, state);
                region.set(x, y + 1, z, self.upper[at]);
            }
            Some(Shape::MossCarpet) => self.place_carpet(region, random, state, (x, y, z)),
            _ => {
                region.set(x, y, z, state);
            }
        }
        true
    }

    /// A pale moss carpet climbs the walls next to it, and sometimes a block
    /// higher still.
    fn place_carpet(
        &self,
        region: &mut Region<'_>,
        random: &mut DecorationRandom,
        state: State,
        (x, y, z): (i32, i32, i32),
    ) {
        let blocks = region.blocks;
        let side = |region: &Region<'_>, y: i32, index: usize| {
            let (dx, dz) = SIDES[index];
            self.sturdy.contains(region.get(x + dx, y, z + dz))
        };
        let mut top = blocks.with(state, "bottom", "false");
        let mut grows = false;
        if blocks.is_air(region.get(x, y + 1, z)) {
            for (index, name) in SIDE_NAMES.iter().enumerate() {
                if side(region, y, index) && side(region, y + 1, index) && random.next_bool() {
                    top = blocks.with(top, name, "low");
                    grows = true;
                }
            }
        }
        let mut base = state;
        for (index, name) in SIDE_NAMES.iter().enumerate() {
            if side(region, y, index) {
                let tall = grows && blocks.property(top, name) == Some("low");
                base = blocks.with(base, name, if tall { "tall" } else { "low" });
            }
        }
        region.set(x, y, z, base);
        if grows {
            region.set(x, y + 1, z, top);
        }
    }
}

fn needs_of(blocks: &BlockTable, state: State, name: &str) -> Needs {
    if VEGETATION_PLANTS.contains(&name) || name.ends_with("_sapling") && name != "bamboo_sapling" {
        return Needs::Soil(VEGETATION);
    }
    match name {
        "dead_bush" | "short_dry_grass" | "tall_dry_grass" => Needs::Soil(DRY),
        "azalea" | "flowering_azalea" => Needs::Soil(AZALEA),
        "mangrove_propagule" => {
            if blocks.property(state, "hanging") == Some("true") {
                Needs::Nothing
            } else {
                Needs::Soil(PROPAGULE)
            }
        }
        "bamboo" | "bamboo_sapling" => Needs::Soil(BAMBOO),
        "wither_rose" => Needs::Soil(WITHER_ROSE),
        "sugar_cane" => Needs::SugarCane,
        "cactus" => Needs::Cactus,
        "cactus_flower" => Needs::CactusFlower,
        "seagrass" | "tall_seagrass" => Needs::SeaFloor(NOT_SEAGRASS),
        "kelp" | "kelp_plant" => Needs::Kelp,
        "lily_pad" => Needs::LilyPad,
        "sea_pickle" | "leaf_litter" => Needs::Floor,
        "moss_carpet" | "pale_moss_carpet" => Needs::AnyFloor,
        "spore_blossom" | "hanging_roots" => Needs::Ceiling,
        "small_dripleaf" => Needs::SmallDripleaf,
        "big_dripleaf" | "big_dripleaf_stem" => Needs::BigDripleaf,
        "brown_mushroom" | "red_mushroom" => Needs::Mushroom,
        "snow" => Needs::SnowLayer,
        _ if name.ends_with("_coral_wall_fan") => blocks
            .property(state, "facing")
            .and_then(|facing| direction(facing).ok())
            .map_or(Needs::Nothing, Needs::Wall),
        _ if name.ends_with("_coral") || name.ends_with("_coral_fan") => Needs::Floor,
        _ => Needs::Nothing,
    }
}
