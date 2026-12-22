//! The vanilla-data world generator of the playable server.
//!
//! Why: terrain has to be produced far faster than players explore it. Blocks
//! are protocol state ids in flat arrays from the first noise sample to the
//! packet, terrain formulas run over whole columns at a time, and every chunk
//! is decorated exactly once, so no work is repeated per neighbour or per
//! block.
//! Done: see the submodules.
//! TODO: structures.
//!
//! The stages and what each needs:
//!
//! ```text
//! terrain(c)   pure function of seed and position
//! decorate(c)  terrain of the 3x3 chunks around c -> writes into those 3x3
//! finish(c)    terrain(c) + the writes of the 3x3 decorations around c
//! light(c)     finish of the 3x3 around c
//! ```

pub mod aquifer;
pub mod biomes;
pub mod blocks;
pub mod carve;
pub mod chunk;
pub mod climate;
pub mod decorate;
pub mod encode;
pub mod engine;
pub mod light;
pub mod noise;
pub mod program;
pub mod region;
pub mod schedule;
pub mod spawn;
pub mod surface;
pub mod terrain;

pub use blocks::{BlockTable, State};
pub use chunk::{HEIGHT, MAX_Y, MIN_Y, TerrainChunk};
pub use engine::{Engine, Made, Saved, Settings};
pub use region::Region;
