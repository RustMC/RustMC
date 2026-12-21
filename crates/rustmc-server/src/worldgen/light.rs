//! Sky and block light of a finished chunk.
//!
//! Why: a client draws black or fully bright terrain unless the server sends
//! light, and a flood fill that visits blocks one at a time is too slow for
//! bulk generation. Here every row of 48 blocks is one machine word, so a
//! whole row gains or loses a light level in a few instructions and the cost
//! hardly depends on how much light there is.
//! Done: skylight that falls without loss through clear blocks, spreads
//! sideways and crosses chunk borders; block light from every emitting state;
//! directional face occlusion for slabs, stairs, farmland, dirt paths and snow
//! layers (including paired partial blocks); one layer below and above the
//! world. Opacities other than 0, 1 and 15 count as 1; no vanilla block has
//! them.
//! TODO: relighting after a single edit; the partial blocks [`occlusion`] still
//! lists.
//! Sources: the level rules on minecraft.wiki `Light` (fetched 2026-12-16);
//! the bit-row flood is RustMC's own design.
//!
//! ```text
//! Shade::of(c)        one pass over a chunk's blocks; worth keeping, since
//!                     the nine chunks around c all need it
//! light_shades(3x3)   join the bit rows, flood levels 15 to 1, pack nibbles
//! ```

mod flood;
pub mod occlusion;
mod shade;

#[cfg(test)]
pub(super) mod fixture;
#[cfg(test)]
mod tests;

pub use flood::LightScratch;
pub use shade::Shade;

use super::blocks::{BlockTable, State};
use super::chunk::{MIN_Y, SECTION_CELLS, SECTIONS};
use super::region::REGION_CHUNKS;

/// Light layers of a chunk: its sections, one below and one above.
pub const LIGHT_LAYERS: usize = SECTIONS + 2;
/// Bytes of one layer: two blocks each.
pub const LAYER_BYTES: usize = SECTION_CELLS / 2;
/// The brightest level.
pub const MAX_LEVEL: u8 = 15;

/// The light levels of one 16x16x16 layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layer {
    /// Level 0 everywhere.
    Empty,
    /// Level 15 everywhere.
    Full,
    /// Two levels per byte in section order, the lower x in the low nibble.
    Nibbles(Box<[u8; LAYER_BYTES]>),
}

impl Layer {
    /// The level of a cell in section order (`y << 8 | z << 4 | x`).
    pub fn level(&self, cell: usize) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Full => MAX_LEVEL,
            Self::Nibbles(bytes) => bytes[cell / 2] >> (cell % 2 * 4) & MAX_LEVEL,
        }
    }
}

/// The light of one chunk, from the layer below the world upwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkLight {
    pub sky: [Layer; LIGHT_LAYERS],
    pub block: [Layer; LIGHT_LAYERS],
}

impl ChunkLight {
    /// Skylight at local `x`, `z` and absolute `y` inside the light layers.
    pub fn sky_at(&self, x: usize, y: i32, z: usize) -> u8 {
        level_at(&self.sky, x, y, z)
    }

    /// Block light at local `x`, `z` and absolute `y` inside the light layers.
    pub fn block_at(&self, x: usize, y: i32, z: usize) -> u8 {
        level_at(&self.block, x, y, z)
    }
}

fn level_at(layers: &[Layer; LIGHT_LAYERS], x: usize, y: i32, z: usize) -> u8 {
    let row = (y - (MIN_Y - 16)) as usize;
    layers[row / 16].level((row % 16) << 8 | z << 4 | x)
}

/// Lights the centre of 3x3 finished chunks, given as block arrays in
/// [`super::chunk::cell`] order and indexed `(dz + 1) * 3 + (dx + 1)`.
///
/// Callers that light many neighbouring chunks should keep each chunk's
/// [`Shade`] and call [`light_shades`]; this reads all nine chunks again.
pub fn light(
    blocks: &BlockTable,
    around: [&[State]; REGION_CHUNKS],
    scratch: &mut LightScratch,
) -> ChunkLight {
    let shades = around.map(|cells| Shade::of(blocks, cells));
    light_shades(shades.each_ref(), scratch)
}

/// Lights the centre of 3x3 chunks from their shades, indexed like [`light`].
pub fn light_shades(around: [&Shade; REGION_CHUNKS], scratch: &mut LightScratch) -> ChunkLight {
    ChunkLight {
        sky: scratch.sky(&around),
        block: scratch.block(&around),
    }
}
