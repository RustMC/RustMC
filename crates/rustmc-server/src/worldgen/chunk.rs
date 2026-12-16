//! One generated chunk as flat arrays of block states and biomes.
//!
//! Why: every stage reads and writes whole columns and sections, so one
//! contiguous array in packet order beats any per-block structure.
//! Done: terrain storage with the two heightmaps decoration starts from.
//! Not done: dimensions other than the Overworld's 384 blocks from y -64.

use super::blocks::{AIR, State};

/// Lowest block y.
pub const MIN_Y: i32 = -64;
/// Blocks in a column.
pub const HEIGHT: usize = 384;
/// One above the highest block y.
pub const MAX_Y: i32 = MIN_Y + HEIGHT as i32;
/// Block columns in a chunk.
pub const COLUMNS: usize = 256;
/// Blocks in a chunk.
pub const CELLS: usize = COLUMNS * HEIGHT;
/// Blocks in a 16-block-high section.
pub const SECTION_CELLS: usize = 4096;
/// Sections in a chunk.
pub const SECTIONS: usize = HEIGHT / 16;
/// 4x4x4 biome cells in a chunk.
pub const BIOME_CELLS: usize = 16 * (HEIGHT / 4);

/// Index of local `x`, `z` and row `y - MIN_Y`: x fastest, then z, then y, as
/// sections are sent.
#[inline]
pub fn cell(x: usize, row: usize, z: usize) -> usize {
    row << 8 | z << 4 | x
}

/// Index of a column: x fastest.
#[inline]
pub fn column(x: usize, z: usize) -> usize {
    z << 4 | x
}

/// Index of a biome cell from local quart coordinates.
#[inline]
pub fn biome_cell(qx: usize, qy: usize, qz: usize) -> usize {
    qy << 4 | qz << 2 | qx
}

/// Terrain, carving and surface of one chunk, before decoration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainChunk {
    pub x: i32,
    pub z: i32,
    /// [`CELLS`] block states in [`cell`] order.
    pub blocks: Vec<State>,
    /// [`BIOME_CELLS`] biome numbers in [`biome_cell`] order.
    pub biomes: Vec<u16>,
    /// First free y above the highest non-air block, per [`column()`].
    pub surface: [i16; COLUMNS],
    /// First free y above the highest block that stops motion.
    pub ocean_floor: [i16; COLUMNS],
}

impl TerrainChunk {
    /// A chunk of one state.
    pub fn filled(x: i32, z: i32, state: State) -> Self {
        Self {
            x,
            z,
            blocks: vec![state; CELLS],
            biomes: vec![0; BIOME_CELLS],
            surface: [MIN_Y as i16; COLUMNS],
            ocean_floor: [MIN_Y as i16; COLUMNS],
        }
    }

    /// Rows from the bottom up to the highest one holding anything but air.
    pub fn used_rows(&self) -> usize {
        let layers = self.blocks.as_chunks::<COLUMNS>().0;
        layers
            .iter()
            .rposition(|layer| *layer != [AIR; COLUMNS])
            .map_or(0, |row| row + 1)
    }

    /// The state at local `x`, `z` and absolute `y` inside the world.
    #[inline]
    pub fn get(&self, x: usize, y: i32, z: usize) -> State {
        self.blocks[cell(x, (y - MIN_Y) as usize, z)]
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: i32, z: usize, state: State) {
        self.blocks[cell(x, (y - MIN_Y) as usize, z)] = state;
    }
}
