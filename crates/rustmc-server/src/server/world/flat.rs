//! Flat ground for the end-to-end tests.
//!
//! Why: these tests need a world to stand on, but the vanilla generator needs
//! the official data files, which are not in the repository. This module is
//! compiled into tests only; a server always generates the vanilla Overworld.
//! Done: bedrock, stone, dirt and a layer of grass, all plains, the same in
//! every column.

use super::column::Column;
use crate::chunk_adapter::{CHUNK_SIDE, OVERWORLD_MIN_Y, RegistryError, RegistryTables};

/// Sea level clients are told.
pub const SEA_LEVEL: i32 = 63;
/// The Y a player stands at anywhere on the flat ground. It is the sea level,
/// the server's first guess of the spawn height, so that players start at
/// the same place in every test.
pub const SURFACE_Y: i32 = SEA_LEVEL;
/// Layers of dirt below the grass.
const DIRT_LAYERS: i32 = 3;

/// The blocks a test registry has, with their protocol ids there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Air,
    Bedrock,
    Stone,
    Dirt,
    GrassBlock,
    Sand,
    Obsidian,
}

impl Block {
    pub const ALL: [Self; 7] = [
        Self::Air,
        Self::Bedrock,
        Self::Stone,
        Self::Dirt,
        Self::GrassBlock,
        Self::Sand,
        Self::Obsidian,
    ];

    pub const fn state_name(self) -> &'static str {
        match self {
            Self::Air => "minecraft:air",
            Self::Bedrock => "minecraft:bedrock",
            Self::Stone => "minecraft:stone",
            Self::Dirt => "minecraft:dirt",
            Self::GrassBlock => "minecraft:grass_block[snowy=false]",
            Self::Sand => "minecraft:sand",
            Self::Obsidian => "minecraft:obsidian",
        }
    }
}

/// The block states of a test registry, as in its JSON file.
pub fn state_ids() -> serde_json::Map<String, serde_json::Value> {
    Block::ALL
        .iter()
        .map(|block| (block.state_name().to_owned(), (*block as u32).into()))
        .collect()
}

/// The biomes of a test registry, as in its JSON file.
pub fn biome_ids() -> serde_json::Map<String, serde_json::Value> {
    std::iter::once(("minecraft:plains".to_owned(), 0.into())).collect()
}

/// The flat ground in the ids of one registry.
#[derive(Debug, Clone)]
pub struct Flat {
    column: Column,
}

impl Flat {
    pub fn resolve(tables: &RegistryTables) -> Result<Self, RegistryError> {
        let id = |block: Block| tables.state(block.state_name()).map(|state| state.id);
        let mut column =
            Column::filled(0, 0, tables.air_state(), tables.biome("minecraft:plains")?);
        let grass_y = SURFACE_Y - 1;
        for y in OVERWORLD_MIN_Y..SURFACE_Y {
            let state = id(match y {
                OVERWORLD_MIN_Y => Block::Bedrock,
                _ if y == grass_y => Block::GrassBlock,
                _ if y >= grass_y - DIRT_LAYERS => Block::Dirt,
                _ => Block::Stone,
            })?;
            for z in 0..CHUNK_SIDE {
                for x in 0..CHUNK_SIDE {
                    column.set(x, y, z, state);
                }
            }
        }
        Ok(Self { column })
    }

    /// The column at `(x, z)`.
    pub fn column(&self, x: i32, z: i32) -> Column {
        let mut column = self.column.clone();
        (column.x, column.z) = (x, z);
        column
    }
}

/// A registry table with exactly the names above.
pub fn tables() -> RegistryTables {
    let ids = |names: serde_json::Map<String, serde_json::Value>| {
        names
            .into_iter()
            .map(|(name, id)| (name, id.as_u64().expect("id") as u32))
            .collect::<Vec<_>>()
    };
    let (states, biomes) = (ids(state_ids()), ids(biome_ids()));
    RegistryTables::new(
        crate::chunk_adapter::SUPPORTED_VERSION,
        crate::chunk_adapter::SUPPORTED_PROTOCOL,
        states.len() as u32,
        biomes.len() as u32,
        states,
        biomes,
    )
    .expect("tables")
}

#[test]
fn every_column_has_a_bedrock_floor_and_open_sky() {
    let tables = tables();
    let column = Flat::resolve(&tables).expect("flat ground").column(-3, 9);
    let at = |y| column.get(3, y, 4);
    assert_eq!(at(OVERWORLD_MIN_Y), Some(Block::Bedrock as u32));
    assert_eq!(at(0), Some(Block::Stone as u32));
    assert_eq!(at(SURFACE_Y - 2), Some(Block::Dirt as u32));
    assert_eq!(at(SURFACE_Y - 1), Some(Block::GrassBlock as u32));
    assert_eq!(at(SURFACE_Y), Some(Block::Air as u32));
    let body =
        crate::chunk_adapter::encode_chunk_body(&column.to_adapter().expect("column"), &tables)
            .expect("encode");
    assert_eq!(body[..8], [0xff, 0xff, 0xff, 0xfd, 0, 0, 0, 9]);
}
