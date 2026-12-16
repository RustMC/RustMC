//! Per-chunk climate: every value that depends only on x and z.
//!
//! Why: continents, erosion, the terrain splines and the estimated surface
//! level are needed at the same 4-block grid by the chunk itself, by its
//! neighbours' edges, by the water table three chunks away and by biomes.
//! They are worked out once per chunk and shared.
//! Done: the flat operations of the terrain program on the chunk's 4x4 grid,
//! the surface estimate, and the chunk's biomes on first use.
//! Not done: nothing known.

use std::sync::OnceLock;

use super::biomes::{BiomeTable, Hints, quantize};
use super::chunk::{BIOME_CELLS, HEIGHT, MIN_Y, biome_cell};
use super::noise::Rows;
use super::program::{CELL_HEIGHT, Column, Id, Program};
use super::surface::BiomeSet;

/// Grid columns along one side of a chunk.
pub const GRID: usize = 4;
/// Biome layers in a chunk.
const LAYERS: usize = HEIGHT / 4;

/// The six climate formulas and the surface estimate.
#[derive(Debug, Clone, Copy)]
pub struct ClimateIds {
    pub temperature: Id,
    pub vegetation: Id,
    pub continents: Id,
    pub erosion: Id,
    pub ridges: Id,
    pub depth: Id,
    pub surface: Id,
}

/// The climate of one chunk.
#[derive(Debug)]
pub struct Climate {
    pub x: i32,
    pub z: i32,
    /// `Program::kept` values of the grid column `z * GRID + x`, one after
    /// another.
    kept: Vec<f32>,
    /// Estimated surface height per grid column.
    pub surface: [i32; GRID * GRID],
    biomes: OnceLock<Box<ChunkBiomes>>,
    /// Corner values of interpolated formulas on the north and west border,
    /// which the neighbours there need as well.
    border: Vec<OnceLock<Box<Corners>>>,
}

/// One column of corner values of an interpolated formula.
#[derive(Debug)]
pub struct Corners {
    pub values: [f32; CORNER_ROWS],
    /// First row whose value only carries the right sign.
    pub signs_from: usize,
}

/// Corner rows in a column of cells.
pub const CORNER_ROWS: usize = HEIGHT / CELL_HEIGHT as usize + 1;
/// Grid columns on the north and west border of a chunk.
const BORDER: usize = 2 * GRID - 1;

/// The biome cells of a chunk and the set of biomes among them.
#[derive(Debug)]
pub struct ChunkBiomes {
    pub cells: [u16; BIOME_CELLS],
    pub set: BiomeSet,
}

impl Climate {
    pub fn new(
        program: &Program,
        ids: &ClimateIds,
        column: &mut Column<'_>,
        x: i32,
        z: i32,
    ) -> Self {
        let mut kept = Vec::with_capacity(GRID * GRID * program.kept.len());
        let mut surface = [0; GRID * GRID];
        for (at, surface) in surface.iter_mut().enumerate() {
            let (gx, gz) = (at % GRID, at / GRID);
            column.move_to(
                x * 16 + gx as i32 * 4,
                z * 16 + gz as i32 * 4,
                Rows {
                    start: 0.0,
                    step: 1.0,
                },
            );
            kept.extend(program.kept.iter().map(|id| column.flat(*id)));
            *surface = column.flat(ids.surface).floor() as i32;
        }
        Self {
            x,
            z,
            kept,
            surface,
            biomes: OnceLock::new(),
            border: (0..BORDER * program.interpolated.len())
                .map(|_| OnceLock::new())
                .collect(),
        }
    }

    /// The flat values of one grid column, in `Program::kept` order.
    #[inline]
    pub fn values(&self, gx: usize, gz: usize) -> &[f32] {
        let count = self.kept.len() / (GRID * GRID);
        let start = (gz * GRID + gx) * count;
        &self.kept[start..start + count]
    }

    /// Moves `column` to a grid column with its flat values supplied.
    pub fn enter(
        &self,
        program: &Program,
        column: &mut Column<'_>,
        gx: usize,
        gz: usize,
        rows: Rows,
    ) {
        column.move_to(
            self.x * 16 + gx as i32 * 4,
            self.z * 16 + gz as i32 * 4,
            rows,
        );
        for (id, value) in program.kept.iter().zip(self.values(gx, gz)) {
            column.preset(*id, *value);
        }
    }

    /// The shared place for corner values, if the grid column has one.
    pub fn border(&self, slot: usize, gx: usize, gz: usize) -> Option<&OnceLock<Box<Corners>>> {
        let at = match (gx, gz) {
            (gx, 0) => gx,
            (0, gz) => GRID - 1 + gz,
            _ => return None,
        };
        self.border.get(slot * BORDER + at)
    }

    /// The chunk's biomes if they were worked out already.
    pub fn known_biomes(&self) -> Option<&ChunkBiomes> {
        self.biomes.get().map(Box::as_ref)
    }

    /// The chunk's biome cells, worked out on first use.
    pub fn biomes(
        &self,
        program: &Program,
        ids: &ClimateIds,
        table: &BiomeTable,
        column: &mut Column<'_>,
        hints: &mut Hints,
    ) -> &ChunkBiomes {
        if let Some(ready) = self.biomes.get() {
            return ready;
        }
        let mut made = Box::new(ChunkBiomes {
            cells: [0; BIOME_CELLS],
            set: 0,
        });
        let rows = Rows {
            start: f64::from(MIN_Y),
            step: 4.0,
        };
        for at in 0..GRID * GRID {
            let (gx, gz) = (at % GRID, at / GRID);
            self.enter(program, column, gx, gz, rows);
            let target = [
                ids.temperature,
                ids.vegetation,
                ids.continents,
                ids.erosion,
                ids.ridges,
            ]
            .map(|id| quantize(column.flat(id)));
            let mut depths = [0i32; LAYERS];
            for (depth, value) in depths.iter_mut().zip(column.rows(ids.depth, 0..LAYERS)) {
                *depth = quantize(*value);
            }
            let mut out = [0u16; LAYERS];
            table.column(&target, &depths, hints, &mut out);
            for (layer, biome) in out.into_iter().enumerate() {
                made.cells[biome_cell(gx, layer, gz)] = biome;
                made.set |= 1 << biome;
            }
        }
        self.biomes.get_or_init(|| made)
    }
}
