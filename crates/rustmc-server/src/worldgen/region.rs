//! What one chunk's decoration sees and writes: the 3x3 chunks around it.
//!
//! Why: trees and veins cross chunk borders. Each chunk is decorated once,
//! against the undecorated terrain of its neighbours, and everything it
//! writes is recorded, so a finished chunk is its own terrain plus the
//! recorded writes of the nine decorations that can reach it. No chunk ever
//! waits for a neighbour's decoration, nothing is decorated twice and the
//! result does not depend on the order chunks are asked for.
//! Done: reads and writes over the 3x3, live heightmaps, biome lookup, the
//! write record and merging it.
//! TODO: features of two neighbouring chunks cannot see each other, so
//! overlapping ones resolve by the merge rule (logs win, then the chunk's own
//! blocks).

use super::blocks::{AIR, BlockTable, State, StateSet};
use super::chunk::{
    COLUMNS, HEIGHT, MAX_Y, MIN_Y, SECTION_CELLS, SECTIONS, TerrainChunk, biome_cell, cell, column,
};
use crate::vanilla::feature::HeightmapKind;

/// Chunks in a region.
pub const REGION_CHUNKS: usize = 9;

/// One recorded block write: the [`cell`] index and the state.
pub type Write = (u32, State);

/// The blocks one chunk's decoration left in each of its 3x3 chunks, indexed
/// `(dz + 1) * 3 + (dx + 1)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decoration {
    pub writes: [Vec<Write>; REGION_CHUNKS],
}

/// Heightmaps that follow decoration, in slot order.
const LIVE: [HeightmapKind; 4] = [
    HeightmapKind::WorldSurface,
    HeightmapKind::OceanFloor,
    HeightmapKind::MotionBlocking,
    HeightmapKind::MotionBlockingNoLeaves,
];

/// A decoration's view of the 3x3 chunks centred on the chunk it decorates.
pub struct Region<'a> {
    pub blocks: &'a BlockTable,
    chunks: [&'a TerrainChunk; REGION_CHUNKS],
    /// Sections changed so far; unchanged ones are read from the terrain.
    changed: Vec<Option<Box<[State; SECTION_CELLS]>>>,
    writes: [Vec<Write>; REGION_CHUNKS],
    /// Live heightmaps per chunk, filled on first use.
    heights: [Option<Box<[[i16; COLUMNS]; LIVE.len()]>>; REGION_CHUNKS],
    origin_x: i32,
    origin_z: i32,
}

impl<'a> Region<'a> {
    /// A region over the chunks `[(dz + 1) * 3 + (dx + 1)]` around the one to
    /// decorate.
    pub fn new(blocks: &'a BlockTable, chunks: [&'a TerrainChunk; REGION_CHUNKS]) -> Self {
        Self {
            blocks,
            origin_x: (chunks[4].x - 1) * 16,
            origin_z: (chunks[4].z - 1) * 16,
            chunks,
            changed: (0..REGION_CHUNKS * SECTIONS).map(|_| None).collect(),
            writes: Default::default(),
            heights: Default::default(),
        }
    }

    /// Chunk coordinates of the chunk being decorated.
    pub fn chunk(&self) -> (i32, i32) {
        (self.chunks[4].x, self.chunks[4].z)
    }

    /// Whether a block position can be read and written.
    #[inline]
    pub fn contains(&self, x: i32, y: i32, z: i32) -> bool {
        (0..48).contains(&(x - self.origin_x))
            && (0..48).contains(&(z - self.origin_z))
            && (MIN_Y..MAX_Y).contains(&y)
    }

    /// Chunk slot and local x, z of a column inside the region.
    #[inline]
    fn locate(&self, x: i32, z: i32) -> Option<(usize, usize, usize)> {
        let (dx, dz) = (x - self.origin_x, z - self.origin_z);
        if !(0..48).contains(&dx) || !(0..48).contains(&dz) {
            return None;
        }
        let slot = (dz as usize >> 4) * 3 + (dx as usize >> 4);
        Some((slot, dx as usize & 15, dz as usize & 15))
    }

    /// The block at a position; air outside the region or the world.
    #[inline]
    pub fn get(&self, x: i32, y: i32, z: i32) -> State {
        let Some((slot, lx, lz)) = self.locate(x, z) else {
            return AIR;
        };
        if !(MIN_Y..MAX_Y).contains(&y) {
            return AIR;
        }
        let index = cell(lx, (y - MIN_Y) as usize, lz);
        match &self.changed[slot * SECTIONS + index / SECTION_CELLS] {
            Some(section) => section[index % SECTION_CELLS],
            None => self.chunks[slot].at(index),
        }
    }

    /// Writes a block; returns false outside the region or the world.
    pub fn set(&mut self, x: i32, y: i32, z: i32, state: State) -> bool {
        let Some((slot, lx, lz)) = self.locate(x, z) else {
            return false;
        };
        if !(MIN_Y..MAX_Y).contains(&y) {
            return false;
        }
        // Fill the heightmaps from the state before this write.
        self.heights(slot);
        let index = cell(lx, (y - MIN_Y) as usize, lz);
        let cells = self.section(slot, index / SECTION_CELLS);
        if std::mem::replace(&mut cells[index % SECTION_CELLS], state) == state {
            return true;
        }
        self.writes[slot].push((index as u32, state));
        self.update_heights(slot, lx, lz, y, state);
        true
    }

    /// Replaces blocks of a row along z by the first target that accepts
    /// them. Bit n of `wanted` stands for the block at `z + n`.
    pub fn replace_row(
        &mut self,
        (x, y, z): (i32, i32, i32),
        mut wanted: u64,
        targets: &[(StateSet, State)],
    ) -> bool {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return false;
        }
        let row = (y - MIN_Y) as usize;
        let mut replaced = false;
        while wanted != 0 {
            let start = wanted.trailing_zeros() as i32;
            // The part of the row inside one chunk.
            let local = (z + start) & 15;
            let part = wanted >> start & ((1 << (16 - local)) - 1);
            wanted &= !(part << start);
            let Some((slot, lx, lz)) = self.locate(x, z + start) else {
                continue;
            };
            self.heights(slot);
            let first = cell(lx, row, lz);
            let mut bits = part;
            while bits != 0 {
                let step = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let index = first + step * 16;
                let cells = self.section(slot, index / SECTION_CELLS);
                let old = &mut cells[index % SECTION_CELLS];
                let Some((_, to)) = targets.iter().find(|(from, _)| from.contains(*old)) else {
                    continue;
                };
                replaced = true;
                if *old != *to {
                    *old = *to;
                    self.writes[slot].push((index as u32, *to));
                    self.update_heights(slot, lx, lz + step, y, *to);
                }
            }
        }
        replaced
    }

    /// A section of the region for writing, copied from the terrain first.
    #[inline]
    fn section(&mut self, slot: usize, section: usize) -> &mut [State; SECTION_CELLS] {
        let base = self.chunks[slot];
        self.changed[slot * SECTIONS + section].get_or_insert_with(|| {
            let mut copy = Box::new([AIR; SECTION_CELLS]);
            let start = section * SECTION_CELLS;
            // Sections of nothing but sky at the top are not kept.
            if let Some(cells) = base.blocks.get(start..start + SECTION_CELLS) {
                copy.copy_from_slice(cells);
            }
            copy
        })
    }

    fn update_heights(&mut self, slot: usize, lx: usize, lz: usize, y: i32, state: State) {
        let at = column(lx, lz);
        let buried =
            |maps: &[[i16; COLUMNS]; LIVE.len()]| maps.iter().all(|map| y + 1 < i32::from(map[at]));
        if self.heights[slot].as_deref().is_some_and(buried) {
            return;
        }
        for (map, kind) in LIVE.into_iter().enumerate() {
            let counted = self.blocks.in_heightmap(state, kind);
            let Some(top) = self.heights[slot]
                .as_ref()
                .map(|maps| i32::from(maps[map][at]))
            else {
                return;
            };
            let new = if counted {
                top.max(y + 1)
            } else if y + 1 == top {
                let (x, z) = self.position(slot, lx, lz);
                let mut below = y;
                while below > MIN_Y && !self.blocks.in_heightmap(self.get(x, below - 1, z), kind) {
                    below -= 1;
                }
                below
            } else {
                top
            };
            if let Some(maps) = self.heights[slot].as_mut() {
                maps[map][at] = new as i16;
            }
        }
    }

    fn position(&self, slot: usize, lx: usize, lz: usize) -> (i32, i32) {
        (
            self.origin_x + (slot % 3 * 16 + lx) as i32,
            self.origin_z + (slot / 3 * 16 + lz) as i32,
        )
    }

    /// The live maps of one chunk, built from its terrain on first use.
    fn heights(&mut self, slot: usize) -> &[[i16; COLUMNS]; LIVE.len()] {
        let (blocks, chunk) = (self.blocks, self.chunks[slot]);
        self.heights[slot].get_or_insert_with(|| {
            let mut maps = Box::new([[MIN_Y as i16; COLUMNS]; LIVE.len()]);
            maps[0] = chunk.surface;
            maps[1] = chunk.ocean_floor;
            for at in 0..COLUMNS {
                for map in 2..LIVE.len() {
                    let mut top = i32::from(chunk.surface[at]);
                    while top > MIN_Y {
                        let state = chunk.at((top - 1 - MIN_Y) as usize * COLUMNS + at);
                        if blocks.in_heightmap(state, LIVE[map]) {
                            break;
                        }
                        top -= 1;
                    }
                    maps[map][at] = top as i16;
                }
            }
            maps
        })
    }

    /// First free y above the column's highest block of a heightmap kind.
    /// The `_WG` kinds are the terrain's and ignore decoration.
    pub fn height(&mut self, kind: HeightmapKind, x: i32, z: i32) -> i32 {
        let Some((slot, lx, lz)) = self.locate(x, z) else {
            return MIN_Y;
        };
        let at = column(lx, lz);
        let map = match kind {
            HeightmapKind::WorldSurfaceWg => return i32::from(self.chunks[slot].surface[at]),
            HeightmapKind::OceanFloorWg => return i32::from(self.chunks[slot].ocean_floor[at]),
            HeightmapKind::WorldSurface => 0,
            HeightmapKind::OceanFloor => 1,
            HeightmapKind::MotionBlocking => 2,
            HeightmapKind::MotionBlockingNoLeaves => 3,
        };
        i32::from(self.heights(slot)[map][at])
    }

    /// The biome number of the 4x4x4 cell holding a block position.
    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        let (slot, lx, lz) = self.locate(x, z)?;
        let row = (y.clamp(MIN_Y, MAX_Y - 1) - MIN_Y) as usize;
        self.chunks[slot]
            .biomes
            .get(biome_cell(lx >> 2, row >> 2, lz >> 2))
            .copied()
    }

    /// The lowest and highest terrain ocean floor of all columns.
    pub fn ground_range(&self) -> (i32, i32) {
        let floors = self.chunks.iter().flat_map(|chunk| chunk.ocean_floor);
        let (low, high) = floors.fold((i16::MAX, i16::MIN), |(low, high), floor| {
            (low.min(floor), high.max(floor))
        });
        (low.into(), high.into())
    }

    /// Which of the first `count` biome numbers occur anywhere in the region.
    pub fn biomes_present(&self, count: usize) -> Vec<bool> {
        let mut present = vec![false; count];
        for chunk in self.chunks {
            let mut last = None;
            for biome in &chunk.biomes {
                // Biomes come in runs; only a change needs a look.
                if last != Some(biome) {
                    if let Some(seen) = present.get_mut(usize::from(*biome)) {
                        *seen = true;
                    }
                    last = Some(biome);
                }
            }
        }
        present
    }

    /// The recorded writes, ending the decoration.
    pub fn finish(self) -> Decoration {
        let mut writes = self.writes;
        for list in &mut writes {
            list.shrink_to_fit();
        }
        Decoration { writes }
    }
}

/// Lays the writes of the nine decorations around a chunk over its terrain.
/// `around` holds them by the decorated chunk's offset from this one, indexed
/// `(dz + 1) * 3 + (dx + 1)`. The blocks replace what `cells` held.
pub fn merge(
    blocks: &BlockTable,
    terrain: &TerrainChunk,
    around: [&Decoration; REGION_CHUNKS],
    cells: &mut Vec<State>,
) {
    cells.clear();
    cells.extend_from_slice(&terrain.blocks);
    cells.resize(COLUMNS * HEIGHT, AIR);
    // The chunk's own decoration first: later writes only fill what it left.
    for &(index, state) in &around[4].writes[4] {
        cells[index as usize] = state;
    }
    for (slot, decoration) in around.into_iter().enumerate() {
        if slot == 4 {
            continue;
        }
        // This chunk seen from the neighbour is the opposite slot.
        for &(index, state) in &decoration.writes[REGION_CHUNKS - 1 - slot] {
            let current = &mut cells[index as usize];
            let untouched = *current == terrain.at(index as usize);
            let wins = blocks.is_log(state) && !blocks.is_log(*current);
            let fills = blocks.is_air(*current) && !blocks.is_air(state);
            if untouched || wins || fills {
                *current = state;
            }
        }
    }
    debug_assert_eq!(cells.len(), COLUMNS * HEIGHT);
}

#[cfg(test)]
mod tests;
