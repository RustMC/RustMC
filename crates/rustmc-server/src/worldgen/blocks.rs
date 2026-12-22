//! Every block state as a small number with its properties precomputed.
//!
//! Why: generation touches millions of blocks per second, so questions such
//! as "is this air", "does it block motion" or "is it in this tag" must be an
//! array read, not a name comparison.
//! Done: names, properties, defaults and property changes from the official
//! `reports/blocks.json`; heightmap, fluid, replaceability and light classes;
//! tag membership as bit sets; block entity types.
//! TODO: exact collision shapes, which no official report contains; `opaque` is
//! derived from the motion tag and a list of non-full blocks.
//!
//! Sources: the official 26.3 block report and block tags; minecraft.wiki
//! `Light` (emission and opacity), `Heightmap`, `Opacity`.

mod entities;
pub(crate) use entities::block_entity_type;

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use crate::vanilla::feature::{BlockTags, HeightmapKind};
use crate::vanilla::worldgen::{WorldgenError, read_json};

/// A protocol block state id. 26.3 has 35,723 states, which fit 16 bits.
pub type State = u16;
/// Air is state 0 in every protocol version.
pub const AIR: State = 0;

const FLAG_AIR: u16 = 1;
const FLAG_WATER: u16 = 1 << 1;
const FLAG_LAVA: u16 = 1 << 2;
const FLAG_LEAVES: u16 = 1 << 3;
const FLAG_LOG: u16 = 1 << 4;
const FLAG_OPAQUE: u16 = 1 << 5;
const FLAG_REPLACEABLE: u16 = 1 << 6;
const FLAG_SOLID: u16 = 1 << 7;
const FLAG_OCEAN_FLOOR: u16 = 1 << 8;
const FLAG_MOTION: u16 = 1 << 9;
const FLAG_MOTION_NO_LEAVES: u16 = 1 << 10;
const FLAG_LIQUID: u16 = 1 << 11;

/// One block: its name, its states and how its properties index them.
#[derive(Debug, Clone)]
pub struct Block {
    pub name: String,
    pub default: State,
    first: State,
    /// Property name, its values in state order and the id step between two
    /// neighbouring values.
    properties: Vec<(String, Vec<String>, u16)>,
    /// The network number of its block entity type, if it has one.
    entity: Option<u32>,
}

/// A set of block states, such as the members of a tag.
#[derive(Debug, Clone, Default)]
pub struct StateSet(Vec<u64>);

impl StateSet {
    fn with_capacity(states: usize) -> Self {
        Self(vec![0; states.div_ceil(64)])
    }

    pub fn insert(&mut self, state: State) {
        if let Some(word) = self.0.get_mut(usize::from(state) / 64) {
            *word |= 1 << (state % 64);
        }
    }

    #[inline]
    pub fn contains(&self, state: State) -> bool {
        self.0
            .get(usize::from(state) / 64)
            .is_some_and(|word| word >> (state % 64) & 1 != 0)
    }
}

/// The block registry of one game version.
#[derive(Debug)]
pub struct BlockTable {
    blocks: Vec<Block>,
    by_name: HashMap<String, u16>,
    /// The block each state belongs to.
    owner: Vec<u16>,
    flags: Vec<u16>,
    /// Light emitted (high nibble) and absorbed (low nibble) per state.
    light: Vec<u8>,
    /// Directional 6-face light occlusion for partial blocks (slabs, stairs, etc.).
    occlusion: Vec<crate::worldgen::light::occlusion::FaceOcclusion>,
    tags: BlockTags,
}

impl BlockTable {
    /// Loads `reports/blocks.json` and the block tags under the data root.
    pub fn load(report: &Path, tags: BlockTags) -> Result<Self, WorldgenError> {
        Self::from_report(&read_json(report)?, tags)
            .map_err(|error| WorldgenError::Invalid(format!("{}: {error}", report.display())))
    }

    /// Gives the blocks that have a block entity the network number of its
    /// type.
    pub fn number_block_entities(
        &mut self,
        id: impl Fn(&str) -> Option<u32>,
    ) -> Result<(), String> {
        for block in &mut self.blocks {
            if let Some(kind) = entities::block_entity_type(&block.name) {
                let kind = format!("minecraft:{kind}");
                let id = id(&kind).ok_or_else(|| format!("no block entity type {kind}"))?;
                block.entity = Some(id);
            }
        }
        Ok(())
    }

    /// The network number of the block entity type of a state's block.
    pub fn block_entity(&self, state: State) -> Option<u32> {
        self.block(state).entity
    }

    /// Builds the table from a parsed block report.
    pub fn from_report(report: &Value, tags: BlockTags) -> Result<Self, String> {
        let object = report.as_object().ok_or("not a JSON object")?;
        let count: usize = object
            .values()
            .filter_map(|block| block.get("states")?.as_array())
            .map(Vec::len)
            .sum();
        if count == 0 || count > usize::from(State::MAX) {
            return Err(format!("{count} block states do not fit a 16-bit id"));
        }
        let mut table = Self {
            blocks: Vec::with_capacity(object.len()),
            by_name: HashMap::with_capacity(object.len()),
            owner: vec![0; count],
            flags: vec![0; count],
            light: vec![0; count],
            occlusion: vec![crate::worldgen::light::occlusion::FaceOcclusion::NONE; count],
            tags,
        };
        for (name, block) in object {
            table
                .add_block(name, block)
                .map_err(|what| format!("{name}: {what}"))?;
        }
        if table.flags[usize::from(AIR)] & FLAG_AIR == 0 {
            return Err("state 0 is not air".to_owned());
        }
        Ok(table)
    }

    fn add_block(&mut self, name: &str, block: &Value) -> Result<(), String> {
        let states = block
            .get("states")
            .and_then(Value::as_array)
            .ok_or("no states")?;
        let id = |state: &Value| {
            state
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|id| State::try_from(id).ok())
                .filter(|id| usize::from(*id) < self.owner.len())
                .ok_or("bad state id")
        };
        let first = id(states.first().ok_or("no states")?)?;
        let mut default = first;
        for (offset, state) in states.iter().enumerate() {
            let state_id = id(state)?;
            if usize::from(state_id) != usize::from(first) + offset {
                return Err("state ids are not consecutive".to_owned());
            }
            if state.get("default").and_then(Value::as_bool) == Some(true) {
                default = state_id;
            }
        }
        let mut properties: Vec<(String, Vec<String>, u16)> = Vec::new();
        if let Some(object) = block.get("properties").and_then(Value::as_object) {
            for (key, values) in object {
                let values: Vec<String> = values
                    .as_array()
                    .ok_or("property without values")?
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                // The step is where this property first changes while every
                // other one keeps its value.
                let read = |state: &Value, key: &str| {
                    state
                        .get("properties")
                        .and_then(|p| p.get(key))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                };
                let start = read(&states[0], key);
                let step = states
                    .iter()
                    .position(|state| read(state, key) != start)
                    .unwrap_or(0);
                properties.push((key.clone(), values, step as u16));
            }
        }
        let index = self.blocks.len() as u16;
        self.blocks.push(Block {
            name: name.to_owned(),
            default,
            first,
            properties,
            entity: None,
        });
        self.by_name.insert(name.to_owned(), index);
        for offset in 0..states.len() {
            let state = usize::from(first) + offset;
            self.owner[state] = index;
        }
        for offset in 0..states.len() {
            let state = first + offset as State;
            let key = self.key(state);
            let flags = self.classify(name, &key);
            self.flags[usize::from(state)] = flags;
            self.light[usize::from(state)] = self.light_class(name, state);
            // Blocks absorbing all light need no face shapes.
            self.occlusion[usize::from(state)] = if self.opacity(state) == 15 {
                crate::worldgen::light::occlusion::FaceOcclusion::NONE
            } else {
                crate::worldgen::light::occlusion::FaceOcclusion::for_block_state(
                    name,
                    &key,
                    &self.tags,
                    |property| self.highest_number(state, property),
                )?
            };
        }
        Ok(())
    }

    fn classify(&self, name: &str, key: &str) -> u16 {
        let mut flags = 0;
        let mut set = |flag: u16, on: bool| {
            if on {
                flags |= flag;
            }
        };
        if matches!(
            name,
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            return FLAG_AIR | FLAG_REPLACEABLE;
        }
        let fluid = crate::vanilla::feature::fluid_from_block_state(key);
        set(FLAG_WATER, fluid.ends_with("water"));
        set(FLAG_LAVA, fluid.ends_with("lava"));
        set(
            FLAG_LIQUID,
            matches!(name, "minecraft:water" | "minecraft:lava"),
        );
        set(FLAG_LEAVES, self.tags.contains("minecraft:leaves", name));
        set(FLAG_LOG, self.tags.contains("minecraft:logs", name));
        set(
            FLAG_REPLACEABLE,
            self.tags.contains("minecraft:replaceable", name),
        );
        let solid = crate::vanilla::feature::is_legacy_solid(name, &self.tags);
        set(FLAG_SOLID, solid);
        set(FLAG_OPAQUE, solid && is_full_opaque(name, key));
        set(
            FLAG_OCEAN_FLOOR,
            HeightmapKind::OceanFloor.matches_block(key, &self.tags),
        );
        set(
            FLAG_MOTION,
            HeightmapKind::MotionBlocking.matches_block(key, &self.tags),
        );
        set(
            FLAG_MOTION_NO_LEAVES,
            HeightmapKind::MotionBlockingNoLeaves.matches_block(key, &self.tags),
        );
        flags
    }

    /// Snow at its highest `layers` value. Measured on official 26.3 it
    /// absorbs all light like a full cube; only lighting treats it so (it is
    /// not a solid opaque block for world generation).
    fn is_full_snow(&self, name: &str, state: State) -> bool {
        if name != "minecraft:snow" {
            return false;
        }
        let highest = self.highest_number(state, "layers");
        let layers = self
            .property(state, "layers")
            .and_then(|v| v.parse::<u8>().ok());
        layers.is_some() && layers == highest
    }

    /// The highest value of a numeric property of `state`'s block.
    fn highest_number(&self, state: State, property: &str) -> Option<u8> {
        self.block(state)
            .properties
            .iter()
            .find(|(key, _, _)| key == property)
            .and_then(|(_, values, _)| values.iter().filter_map(|v| v.parse::<u8>().ok()).max())
    }

    fn light_class(&self, name: &str, state: State) -> u8 {
        let flags = self.flags[usize::from(state)];
        let absorbed = if flags & FLAG_OPAQUE != 0 || self.is_full_snow(name, state) {
            15
        } else if flags & (FLAG_WATER | FLAG_LAVA | FLAG_LEAVES) != 0
            || matches!(
                name,
                "minecraft:ice"
                    | "minecraft:frosted_ice"
                    | "minecraft:cobweb"
                    | "minecraft:powder_snow"
            )
        {
            1
        } else {
            0
        };
        let property = |key: &str| self.property(state, key).unwrap_or_default();
        let emitted = match name {
            "minecraft:lava"
            | "minecraft:glowstone"
            | "minecraft:sea_lantern"
            | "minecraft:shroomlight"
            | "minecraft:ochre_froglight"
            | "minecraft:verdant_froglight"
            | "minecraft:pearlescent_froglight"
            | "minecraft:jack_o_lantern"
            | "minecraft:lantern"
            | "minecraft:beacon"
            | "minecraft:conduit"
            | "minecraft:end_portal"
            | "minecraft:fire" => 15,
            "minecraft:torch" | "minecraft:wall_torch" | "minecraft:end_rod" => 14,
            "minecraft:cave_vines" | "minecraft:cave_vines_plant"
                if property("berries") == "true" =>
            {
                14
            }
            "minecraft:soul_torch"
            | "minecraft:soul_wall_torch"
            | "minecraft:soul_lantern"
            | "minecraft:crying_obsidian"
            | "minecraft:soul_fire" => 10,
            "minecraft:glow_lichen" => 7,
            "minecraft:sculk_catalyst" => 6,
            "minecraft:amethyst_cluster" => 5,
            "minecraft:large_amethyst_bud" => 4,
            "minecraft:magma_block" => 3,
            "minecraft:medium_amethyst_bud" | "minecraft:firefly_bush" => 2,
            "minecraft:small_amethyst_bud"
            | "minecraft:brown_mushroom"
            | "minecraft:brewing_stand"
            | "minecraft:sculk_sensor" => 1,
            "minecraft:sea_pickle" if property("waterlogged") == "true" => {
                3 + 3 * property("pickles").parse::<u8>().unwrap_or(1)
            }
            "minecraft:light" => property("level").parse().unwrap_or(0),
            "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker"
                if property("lit") == "true" =>
            {
                13
            }
            "minecraft:campfire" if property("lit") == "true" => 15,
            "minecraft:soul_campfire" if property("lit") == "true" => 10,
            "minecraft:redstone_ore" | "minecraft:deepslate_redstone_ore"
                if property("lit") == "true" =>
            {
                9
            }
            "minecraft:redstone_lamp" if property("lit") == "true" => 15,
            _ => 0,
        };
        emitted << 4 | absorbed
    }

    /// Number of block states.
    pub fn len(&self) -> usize {
        self.owner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.owner.is_empty()
    }

    pub fn tags(&self) -> &BlockTags {
        &self.tags
    }

    /// The block a state belongs to.
    pub fn block(&self, state: State) -> &Block {
        &self.blocks[usize::from(self.owner[usize::from(state)])]
    }

    /// The block's name, such as `minecraft:oak_log`.
    pub fn name(&self, state: State) -> &str {
        &self.block(state).name
    }

    /// The default state of a block by name.
    pub fn default_state(&self, name: &str) -> Option<State> {
        self.by_name
            .get(name)
            .map(|index| self.blocks[usize::from(*index)].default)
    }

    /// Whether two states belong to the same block.
    #[inline]
    pub fn same_block(&self, a: State, b: State) -> bool {
        self.owner[usize::from(a)] == self.owner[usize::from(b)]
    }

    /// The value of one property of a state.
    pub fn property(&self, state: State, key: &str) -> Option<&str> {
        let block = self.block(state);
        let (_, values, step) = block.properties.iter().find(|(name, _, _)| name == key)?;
        if *step == 0 {
            return values.first().map(String::as_str);
        }
        let index = usize::from((state - block.first) / step) % values.len();
        values.get(index).map(String::as_str)
    }

    /// The state with one property changed; unchanged when the block has no
    /// such property or value.
    pub fn with(&self, state: State, key: &str, value: &str) -> State {
        let block = self.block(state);
        let Some((_, values, step)) = block.properties.iter().find(|(name, _, _)| name == key)
        else {
            return state;
        };
        let Some(wanted) = values.iter().position(|v| v == value) else {
            return state;
        };
        if *step == 0 {
            return state;
        }
        let current = (state - block.first) / step % values.len() as u16;
        state - current * step + wanted as u16 * step
    }

    /// `name` or `name[key=value,...]` with keys sorted.
    pub fn key(&self, state: State) -> String {
        let block = self.block(state);
        if block.properties.is_empty() {
            return block.name.clone();
        }
        let mut pairs: Vec<String> = block
            .properties
            .iter()
            .filter_map(|(key, _, _)| Some(format!("{key}={}", self.property(state, key)?)))
            .collect();
        pairs.sort_unstable();
        format!("{}[{}]", block.name, pairs.join(","))
    }

    /// Parses a state from data: a name, `name[key=value]`, or an object with
    /// `id`/`Name` and `properties`/`Properties`. Unnamed properties keep the
    /// block's defaults.
    pub fn parse(&self, value: &Value) -> Result<State, String> {
        if let Some(text) = value.as_str() {
            let (name, rest) = text.split_once('[').unwrap_or((text, ""));
            let mut state = self.named(name)?;
            for pair in rest
                .trim_end_matches(']')
                .split(',')
                .filter(|p| !p.is_empty())
            {
                let (key, value) = pair.split_once('=').ok_or("malformed property")?;
                state = self.with(state, key.trim(), value.trim());
            }
            return Ok(state);
        }
        let name = ["id", "Name", "name"]
            .iter()
            .find_map(|key| value.get(key)?.as_str())
            .ok_or_else(|| format!("not a block state: {value}"))?;
        let mut state = self.named(name)?;
        for key in ["properties", "Properties"] {
            if let Some(properties) = value.get(key).and_then(Value::as_object) {
                for (key, value) in properties {
                    if let Some(value) = value.as_str() {
                        state = self.with(state, key, value);
                    }
                }
            }
        }
        Ok(state)
    }

    fn named(&self, name: &str) -> Result<State, String> {
        let full = if name.contains(':') {
            name.to_owned()
        } else {
            format!("minecraft:{name}")
        };
        self.default_state(&full)
            .ok_or_else(|| format!("unknown block {full}"))
    }

    /// The states of every block in a tag (`minecraft:logs`, no `#`).
    pub fn tag(&self, tag: &str) -> StateSet {
        self.states_where(|name| self.tags.contains(tag, name))
    }

    /// The states of the named blocks.
    pub fn states_of(&self, names: &[&str]) -> StateSet {
        self.states_where(|name| names.contains(&name))
    }

    /// The states of a `"name"`, `"#tag"` or list holder set from data.
    pub fn holder_set(&self, value: &Value) -> StateSet {
        let items: Vec<&str> = match value {
            Value::String(one) => vec![one.as_str()],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        self.states_where(|name| {
            items.iter().any(|item| match item.strip_prefix('#') {
                Some(tag) => self.tags.contains(tag, name),
                None => *item == name,
            })
        })
    }

    fn states_where(&self, mut member: impl FnMut(&str) -> bool) -> StateSet {
        let mut set = StateSet::with_capacity(self.len());
        let wanted: Vec<bool> = self
            .blocks
            .iter()
            .map(|block| member(&block.name))
            .collect();
        for (state, owner) in self.owner.iter().enumerate() {
            if wanted[usize::from(*owner)] {
                set.insert(state as State);
            }
        }
        set
    }

    #[inline]
    fn has(&self, state: State, flags: u16) -> bool {
        self.flags[usize::from(state)] & flags != 0
    }

    #[inline]
    pub fn is_air(&self, state: State) -> bool {
        self.has(state, FLAG_AIR)
    }

    /// Holds water: the fluid itself, waterlogged blocks and water plants.
    #[inline]
    pub fn has_water(&self, state: State) -> bool {
        self.has(state, FLAG_WATER)
    }

    #[inline]
    pub fn has_lava(&self, state: State) -> bool {
        self.has(state, FLAG_LAVA)
    }

    #[inline]
    pub fn has_fluid(&self, state: State) -> bool {
        self.has(state, FLAG_WATER | FLAG_LAVA)
    }

    /// The water or lava block itself.
    #[inline]
    pub fn is_liquid(&self, state: State) -> bool {
        self.has(state, FLAG_LIQUID)
    }

    #[inline]
    pub fn is_leaves(&self, state: State) -> bool {
        self.has(state, FLAG_LEAVES)
    }

    #[inline]
    pub fn is_log(&self, state: State) -> bool {
        self.has(state, FLAG_LOG)
    }

    /// A full cube that light cannot pass.
    #[inline]
    pub fn is_opaque(&self, state: State) -> bool {
        self.has(state, FLAG_OPAQUE)
    }

    #[inline]
    pub fn is_replaceable(&self, state: State) -> bool {
        self.has(state, FLAG_REPLACEABLE)
    }

    /// The legacy "solid" class: blocks that stop motion.
    #[inline]
    pub fn is_solid(&self, state: State) -> bool {
        self.has(state, FLAG_SOLID)
    }

    /// Whether a heightmap of this kind counts the state.
    #[inline]
    pub fn in_heightmap(&self, state: State, kind: HeightmapKind) -> bool {
        match kind {
            HeightmapKind::WorldSurfaceWg | HeightmapKind::WorldSurface => !self.is_air(state),
            HeightmapKind::OceanFloorWg | HeightmapKind::OceanFloor => {
                self.has(state, FLAG_OCEAN_FLOOR)
            }
            HeightmapKind::MotionBlocking => self.has(state, FLAG_MOTION),
            HeightmapKind::MotionBlockingNoLeaves => self.has(state, FLAG_MOTION_NO_LEAVES),
        }
    }

    /// Light levels absorbed when light passes through (0 to 15).
    #[inline]
    pub fn opacity(&self, state: State) -> u8 {
        self.light[usize::from(state)] & 15
    }

    /// Light emitted (0 to 15).
    #[inline]
    pub fn emission(&self, state: State) -> u8 {
        self.light[usize::from(state)] >> 4
    }

    /// Directional face occlusion of `state` (`NONE` for full cubes and open blocks).
    #[inline]
    pub fn occlusion(&self, state: State) -> crate::worldgen::light::occlusion::FaceOcclusion {
        self.occlusion[usize::from(state)]
    }
}

/// Solid blocks that are not full opaque cubes, by name ending.
const NON_FULL_ENDINGS: [&str; 24] = [
    "_leaves",
    "_slab",
    "_stairs",
    "_fence",
    "_fence_gate",
    "_wall",
    "_door",
    "_trapdoor",
    "_pane",
    "_bars",
    "_bed",
    "_sign",
    "_banner",
    "_carpet",
    "_button",
    "_pressure_plate",
    "_skull",
    "_head",
    "_candle",
    "glass",
    "_bud",
    "_chain",
    "_coral_fan",
    "_shulker_box",
];

/// Solid blocks that are not full opaque cubes, by exact name.
const NON_FULL: [&str; 46] = [
    "ice",
    "frosted_ice",
    "cobweb",
    "bamboo",
    "bamboo_sapling",
    "amethyst_cluster",
    "sculk_vein",
    "pointed_dripstone",
    "firefly_bush",
    "conduit",
    "turtle_egg",
    "dried_ghast",
    "bell",
    "lantern",
    "soul_lantern",
    "lightning_rod",
    "cactus",
    "chest",
    "trapped_chest",
    "ender_chest",
    "lectern",
    "enchanting_table",
    "end_portal_frame",
    "brewing_stand",
    "cauldron",
    "water_cauldron",
    "lava_cauldron",
    "powder_snow_cauldron",
    "hopper",
    "anvil",
    "chipped_anvil",
    "damaged_anvil",
    "grindstone",
    "stonecutter",
    "campfire",
    "soul_campfire",
    "composter",
    "dirt_path",
    "farmland",
    "honey_block",
    "slime_block",
    "spawner",
    "trial_spawner",
    "vault",
    "mangrove_roots",
    "decorated_pot",
];

fn is_full_opaque(name: &str, key: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if short == "tinted_glass" {
        return true;
    }
    if short.ends_with("_slab") {
        return key.contains("type=double");
    }
    !NON_FULL_ENDINGS
        .iter()
        .any(|ending| short.ends_with(ending))
        && !NON_FULL.contains(&short)
}

#[cfg(test)]
mod tests;
