//! Biomes of single blocks of one chunk.
//!
//! Why: surface rules ask for the biome of individual blocks, which comes
//! from one of eight cells around them; most of the time all eight agree.
//! Done: the chunk and its margin. Not done: nothing known.
//!
//! Sources: minecraft.wiki `Biome` (biome blending); see [`Blur`].

use crate::worldgen::biomes::{Blur, Corners, nearest, offsets};
use crate::worldgen::chunk::{HEIGHT, MIN_Y, biome_cell};
use crate::worldgen::climate::ChunkBiomes;

use super::cells::CELLS_WIDE;

/// Biome cells of one chunk and one cell around it.
pub struct Nearby {
    west: i32,
    north: i32,
    cells: Vec<u16>,
}

/// Cells along one side of [`Nearby`] and its layers.
const NEARBY_SIDE: usize = CELLS_WIDE + 2;
const NEARBY_LAYERS: usize = HEIGHT / 4;

impl Nearby {
    pub fn new(x: i32, z: i32) -> Self {
        Self {
            west: x * CELLS_WIDE as i32 - 1,
            north: z * CELLS_WIDE as i32 - 1,
            cells: vec![0; NEARBY_SIDE * NEARBY_SIDE * NEARBY_LAYERS],
        }
    }

    pub fn copy_column(&mut self, qx: i32, qz: i32, biomes: &ChunkBiomes) {
        let column = (qz + 1) as usize * NEARBY_SIDE + (qx + 1) as usize;
        let (lx, lz) = ((qx & 3) as usize, (qz & 3) as usize);
        for layer in 0..NEARBY_LAYERS {
            self.cells[column * NEARBY_LAYERS + layer] = biomes.cells[biome_cell(lx, layer, lz)];
        }
    }

    #[inline]
    fn get(&self, (qx, qy, qz): (i32, i32, i32)) -> u16 {
        let layer = (qy - (MIN_Y >> 2)).clamp(0, NEARBY_LAYERS as i32 - 1) as usize;
        let column = (qz - self.north) as usize * NEARBY_SIDE + (qx - self.west) as usize;
        self.cells
            .get(column * NEARBY_LAYERS + layer)
            .copied()
            .unwrap_or(0)
    }

    /// The biome of a block. `last` keeps what the blocks of one column
    /// between the same cell centres have in common.
    #[inline]
    pub fn biome(&self, blur: &Blur, (x, y, z): (i32, i32, i32), last: &mut Between) -> u16 {
        let layer = (y - 2) >> 2;
        if last.layer != layer {
            let (qx, qz) = ((x - 2) >> 2, (z - 2) >> 2);
            last.layer = layer;
            last.biomes = std::array::from_fn(|corner| {
                let (dx, dy, dz) = offsets(corner);
                self.get((qx + dx, layer + dy, qz + dz))
            });
            last.mixed = last.biomes.iter().any(|biome| *biome != last.biomes[0]);
            if last.mixed {
                last.corners = blur.corners(qx, layer, qz);
            }
        }
        if last.mixed {
            last.biomes[nearest(&last.corners, x, y, z)]
        } else {
            last.biomes[0]
        }
    }
}

/// The eight biome cells around the blocks looked at last.
pub struct Between {
    layer: i32,
    mixed: bool,
    biomes: [u16; 8],
    corners: Corners,
}

impl Default for Between {
    fn default() -> Self {
        Self {
            layer: i32::MIN,
            mixed: false,
            biomes: [0; 8],
            corners: [[0.0; 3]; 8],
        }
    }
}
