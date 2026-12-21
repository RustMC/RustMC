//! The flood fill: 48 blocks per machine word, one light level at a time.
//!
//! Why: light loses one level per step, so the blocks of level `n - 1` are
//! exactly the unlit neighbours of the blocks of level `n`. With x rows as
//! bits those neighbours are two shifts and four ORs for a whole row, with no
//! queue and no branch per block. Rows touching directional partial blocks
//! (slabs, stairs, farmland, dirt paths, snow layers) mask each of the six
//! incoming directions with precomputed bit planes, keeping the fast path
//! untouched for ordinary terrain.
//! Done: skylight and block light for the centre of 3x3 chunks, including
//! directional face occlusion. Wider vector instructions are left out: they
//! would need unsafe calls.
//!
//! The window is 48x48 columns with the centre chunk at 16..32. Light of level
//! `n` can still reach the centre from `n - 1` blocks away, so the z range
//! shrinks by one on each side per level.

use super::occlusion::{Dir, FaceOcclusion};
use super::shade::{Rows, Shade};
use super::{LAYER_BYTES, LIGHT_LAYERS, Layer, MAX_LEVEL};
use crate::worldgen::chunk::HEIGHT;
use crate::worldgen::region::REGION_CHUNKS;

/// Block columns along one side of the window.
const SIDE: usize = 48;
/// First row and column of the centre chunk in the window.
const CENTRE: usize = 16;
/// Rows of the layer below the world, and of any other layer.
const LAYER_ROWS: usize = 16;
/// Rows of the window, from 16 below the world to 16 above it.
const ROWS: usize = LIGHT_LAYERS * LAYER_ROWS;
/// All columns of a window row.
const WHOLE: u64 = (1 << SIDE) - 1;
/// Bits of a light level.
const LEVEL_BITS: usize = 4;

/// One layer of blocks in the window: a word of x per z.
type Plane = [u64; SIDE];
const DARK: Plane = [0; SIDE];
const OPEN_PLANE: Plane = [WHOLE; SIDE];

/// Indices into per-row incoming-direction allow masks.
const FROM_WEST: usize = 0; // neighbor at x - 1 stepping East into x
const FROM_EAST: usize = 1; // neighbor at x + 1 stepping West into x
const FROM_NORTH: usize = 2; // neighbor at z - 1 stepping South into z
const FROM_SOUTH: usize = 3; // neighbor at z + 1 stepping North into z
const FROM_BELOW: usize = 4; // neighbor at row - 1 stepping Up into row
const FROM_ABOVE: usize = 5; // neighbor at row + 1 stepping Down into row

/// The levels of one layer of centre blocks, one bit row per level bit.
type Levels = [Rows; LEVEL_BITS];
const UNLIT: Levels = [[0; 16]; LEVEL_BITS];

/// Emitting blocks of one window row.
#[derive(Debug, Clone, Copy)]
struct Seed {
    row: usize,
    z: usize,
    mask: u64,
}

/// Buffers reused from chunk to chunk.
///
/// `front` and `next` hold one empty plane below and above the window, so row
/// `r` is at index `r + 1`.
#[derive(Debug)]
pub struct LightScratch {
    /// Blocks that light may still enter.
    open: Vec<Plane>,
    front: Vec<Plane>,
    next: Vec<Plane>,
    /// Whether each plane of `front` and `next` has any bit set.
    live: Vec<bool>,
    next_live: Vec<bool>,
    levels: Vec<Levels>,
    seeds: [Vec<Seed>; MAX_LEVEL as usize + 1],
    /// Sparse per-row directional shapes `(x, z, shape)` in window coordinates.
    row_shapes: Vec<Vec<(u8, u8, FaceOcclusion)>>,
    /// Whether `row` has directional edge blocking (`allow_from[row]` is active).
    row_shaped: Vec<bool>,
    /// Incoming-direction allow masks `[FROM_WEST..=FROM_ABOVE]` per row.
    allow_from: Vec<[Plane; 6]>,
    /// Rows touched during the last `prepare_shapes`, for fast reset.
    dirty_shape_rows: Vec<usize>,
    /// Rows that hold shaped cells, sorted, for one ascending pass.
    shape_rows: Vec<usize>,
    /// Dense `SIDE * SIDE` shape grids of three consecutive rows (slot
    /// `row % 3`), so a neighbour lookup is one index. Only the cells written
    /// are cleared again, which keeps the work linear in shaped cells.
    dense: [Vec<FaceOcclusion>; 3],
    /// The row each `dense` slot holds, `NO_ROW` if none.
    dense_row: [usize; 3],
    has_shapes: bool,
}

/// `dense_row` value of an empty slot.
const NO_ROW: usize = usize::MAX;

impl Default for LightScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl LightScratch {
    pub fn new() -> Self {
        Self {
            open: vec![DARK; ROWS],
            front: vec![DARK; ROWS + 2],
            next: vec![DARK; ROWS + 2],
            live: vec![false; ROWS + 2],
            next_live: vec![false; ROWS + 2],
            levels: vec![UNLIT; ROWS],
            seeds: Default::default(),
            row_shapes: vec![Vec::new(); ROWS],
            row_shaped: vec![false; ROWS],
            allow_from: vec![[OPEN_PLANE; 6]; ROWS],
            dirty_shape_rows: Vec::new(),
            shape_rows: Vec::new(),
            dense: std::array::from_fn(|_| vec![FaceOcclusion::NONE; SIDE * SIDE]),
            dense_row: [NO_ROW; 3],
            has_shapes: false,
        }
    }

    /// Skylight of the centre chunk.
    pub(super) fn sky(&mut self, around: &[&Shade; REGION_CHUNKS]) -> [Layer; LIGHT_LAYERS] {
        // Every row from `top` up is clear in all nine chunks and so at 15.
        // Row `top` itself belongs to the flood because it lights what is
        // below; whole layers above it need no work.
        let top = LAYER_ROWS + around.iter().map(|s| s.top).max().unwrap_or(0);
        let rows = (top / LAYER_ROWS + 1) * LAYER_ROWS;
        self.prepare(around, 0, rows);

        let mut direct = [WHOLE; SIDE];
        for row in (0..rows).rev() {
            if self.has_shapes && self.row_shaped[row] {
                let from_above = &self.allow_from[row][FROM_ABOVE];
                for (d, allow) in direct.iter_mut().zip(from_above) {
                    *d &= *allow;
                }
            }
            if let Some(world_row) = world_row(row) {
                let mut any = 0;
                for (z, (direct, dim)) in direct
                    .iter_mut()
                    .zip(join(around, world_row, |shade, row| &shade.dim[row]))
                    .enumerate()
                {
                    *direct &= !dim;
                    // Columns the flood never looks at must not keep the scan
                    // going.
                    if (1..SIDE - 1).contains(&z) {
                        any |= *direct;
                    }
                }
                if any == 0 {
                    break;
                }
            }
            self.front[row + 1] = direct;
            self.live[row + 1] = true;
            for (open, direct) in self.open[row].iter_mut().zip(&direct) {
                *open &= !direct;
            }
            record(&mut self.levels[row], &direct, MAX_LEVEL);
        }
        for level in (1..MAX_LEVEL).rev() {
            if !self.spread(level, 0, rows) {
                break;
            }
            self.advance();
        }
        self.pack(0, rows, &Layer::Full)
    }

    /// Block light of the centre chunk.
    pub(super) fn block(&mut self, around: &[&Shade; REGION_CHUNKS]) -> [Layer; LIGHT_LAYERS] {
        for seeds in &mut self.seeds {
            seeds.clear();
        }
        let (mut low, mut high) = (ROWS, 0);
        for (slot, shade) in around.iter().enumerate() {
            let (dx, dz) = (slot % 3 * 16, slot / 3 * 16);
            for emitters in &shade.emitters {
                let z = dz + usize::from(emitters.z);
                if !reach(emitters.level).contains(&z) {
                    continue;
                }
                let row = usize::from(emitters.row) + LAYER_ROWS;
                low = low.min(row);
                high = high.max(row);
                self.seeds[usize::from(emitters.level)].push(Seed {
                    row,
                    z,
                    mask: u64::from(emitters.mask) << dx,
                });
            }
        }
        if low > high {
            return std::array::from_fn(|_| Layer::Empty);
        }
        // Light climbs and falls at most 14 rows from its source.
        let distance = usize::from(MAX_LEVEL) - 1;
        let first = low.saturating_sub(distance) / LAYER_ROWS * LAYER_ROWS;
        let last = ((high + distance) / LAYER_ROWS + 1) * LAYER_ROWS;
        let last = last.min(ROWS);
        self.prepare(around, first, last);
        for level in (1..=MAX_LEVEL).rev() {
            self.spread(level, first, last);
            self.seed(level);
            self.advance();
        }
        self.pack(first, last, &Layer::Empty)
    }

    /// Clears the rows `first..last`, marks open cells, and builds directional
    /// occlusion allow masks for any rows touching partial blocks.
    fn prepare(&mut self, around: &[&Shade; REGION_CHUNKS], first: usize, last: usize) {
        // Including the planes on either side, which are read but never lit.
        for planes in [&mut self.front, &mut self.next] {
            planes[first..last + 2].fill(DARK);
        }
        for live in [&mut self.live, &mut self.next_live] {
            live[first..last + 2].fill(false);
        }
        self.levels[first..last].fill(UNLIT);
        for row in first..last {
            let open = &mut self.open[row];
            *open = [WHOLE; SIDE];
            if let Some(world_row) = world_row(row) {
                let opaque = join(around, world_row, |shade, row| &shade.opaque[row]);
                for (open, opaque) in open.iter_mut().zip(opaque) {
                    *open = WHOLE & !opaque;
                }
            }
        }
        self.prepare_shapes(around, first, last);
    }

    /// Populates `allow_from` bitmasks only for rows adjacent to shaped blocks.
    ///
    /// Linear in the number of shaped cells: rows are visited once in
    /// ascending order and neighbour shapes are read from three dense row
    /// grids (see `dense`).
    fn prepare_shapes(&mut self, around: &[&Shade; REGION_CHUNKS], first: usize, last: usize) {
        // Empty the dense slots while their rows' cell lists still exist.
        for slot in 0..3 {
            unload_dense(
                &mut self.dense[slot],
                &mut self.dense_row[slot],
                &self.row_shapes,
            );
        }
        for row in self.dirty_shape_rows.drain(..) {
            self.row_shapes[row].clear();
            self.row_shaped[row] = false;
            self.allow_from[row] = [OPEN_PLANE; 6];
        }
        self.shape_rows.clear();
        self.has_shapes = false;

        if around.iter().all(|s| s.shaped.is_empty()) {
            return;
        }
        let min_row = first.saturating_sub(1);
        let max_row = (last + 1).min(ROWS);
        for (slot, shade) in around.iter().enumerate() {
            if shade.shaped.is_empty() {
                continue;
            }
            let (dx, dz) = ((slot % 3 * 16) as u8, (slot / 3 * 16) as u8);
            for cell in &shade.shaped {
                let row = usize::from(cell.row) + LAYER_ROWS;
                if row < min_row || row >= max_row {
                    continue;
                }
                if self.row_shapes[row].is_empty() {
                    self.shape_rows.push(row);
                    if !self.row_shaped[row] {
                        self.dirty_shape_rows.push(row);
                    }
                }
                self.row_shapes[row].push((dx + cell.x, dz + cell.z, cell.shape));
                self.has_shapes = true;
            }
        }
        if !self.has_shapes {
            return;
        }
        self.shape_rows.sort_unstable();

        for index in 0..self.shape_rows.len() {
            let row = self.shape_rows[index];
            let lowest = row.saturating_sub(1);
            let highest = (row + 1).min(ROWS - 1);
            for near in lowest..=highest {
                if !self.row_shaped[near] {
                    if self.row_shapes[near].is_empty() {
                        self.dirty_shape_rows.push(near);
                    }
                    self.row_shaped[near] = true;
                }
                let slot = near % 3;
                if self.dense_row[slot] != near {
                    unload_dense(
                        &mut self.dense[slot],
                        &mut self.dense_row[slot],
                        &self.row_shapes,
                    );
                    for &(x, z, shape) in &self.row_shapes[near] {
                        self.dense[slot][usize::from(z) * SIDE + usize::from(x)] = shape;
                    }
                    self.dense_row[slot] = near;
                }
            }
            let at = |dense: &[Vec<FaceOcclusion>; 3], r: usize, x: usize, z: usize| {
                dense[r % 3][z * SIDE + x]
            };
            for cell in 0..self.row_shapes[row].len() {
                let (x, z, shape) = self.row_shapes[row][cell];
                let (ux, uz) = (usize::from(x), usize::from(z));
                // Check all 6 neighbours for both leaving `shape` and entering `shape`.
                if ux > 0 {
                    let nb = at(&self.dense, row, ux - 1, uz);
                    if shape.blocks_step(nb, Dir::West) {
                        self.allow_from[row][FROM_EAST][uz] &= !(1u64 << (ux - 1));
                    }
                    if nb.blocks_step(shape, Dir::East) {
                        self.allow_from[row][FROM_WEST][uz] &= !(1u64 << ux);
                    }
                }
                if ux + 1 < SIDE {
                    let nb = at(&self.dense, row, ux + 1, uz);
                    if shape.blocks_step(nb, Dir::East) {
                        self.allow_from[row][FROM_WEST][uz] &= !(1u64 << (ux + 1));
                    }
                    if nb.blocks_step(shape, Dir::West) {
                        self.allow_from[row][FROM_EAST][uz] &= !(1u64 << ux);
                    }
                }
                if uz > 0 {
                    let nb = at(&self.dense, row, ux, uz - 1);
                    if shape.blocks_step(nb, Dir::North) {
                        self.allow_from[row][FROM_SOUTH][uz - 1] &= !(1u64 << ux);
                    }
                    if nb.blocks_step(shape, Dir::South) {
                        self.allow_from[row][FROM_NORTH][uz] &= !(1u64 << ux);
                    }
                }
                if uz + 1 < SIDE {
                    let nb = at(&self.dense, row, ux, uz + 1);
                    if shape.blocks_step(nb, Dir::South) {
                        self.allow_from[row][FROM_NORTH][uz + 1] &= !(1u64 << ux);
                    }
                    if nb.blocks_step(shape, Dir::North) {
                        self.allow_from[row][FROM_SOUTH][uz] &= !(1u64 << ux);
                    }
                }
                if row > 0 {
                    let nb = at(&self.dense, row - 1, ux, uz);
                    if shape.blocks_step(nb, Dir::Down) {
                        self.allow_from[row - 1][FROM_ABOVE][uz] &= !(1u64 << ux);
                    }
                    if nb.blocks_step(shape, Dir::Up) {
                        self.allow_from[row][FROM_BELOW][uz] &= !(1u64 << ux);
                    }
                }
                if row + 1 < ROWS {
                    let nb = at(&self.dense, row + 1, ux, uz);
                    if shape.blocks_step(nb, Dir::Up) {
                        self.allow_from[row + 1][FROM_BELOW][uz] &= !(1u64 << ux);
                    }
                    if nb.blocks_step(shape, Dir::Down) {
                        self.allow_from[row][FROM_ABOVE][uz] &= !(1u64 << ux);
                    }
                }
            }
        }
    }

    /// Lights the open neighbours of `front` at `level`, into `next`. Returns
    /// whether there were any.
    fn spread(&mut self, level: u8, first: usize, last: usize) -> bool {
        let range = reach(level);
        let mut lit = false;
        for row in first..last {
            let at = row + 1;
            if !(self.live[at - 1] || self.live[at] || self.live[at + 1]) {
                // What was here two levels ago must not be read again.
                if self.next_live[at] {
                    self.next[at] = DARK;
                    self.next_live[at] = false;
                }
                continue;
            }
            let any = if self.has_shapes && self.row_shaped[row] {
                spread_row_shaped(
                    [&self.front[at - 1], &self.front[at], &self.front[at + 1]],
                    &self.allow_from[row],
                    &mut self.open[row],
                    &mut self.next[at],
                    range.clone(),
                )
            } else {
                spread_row(
                    [&self.front[at - 1], &self.front[at], &self.front[at + 1]],
                    &mut self.open[row],
                    &mut self.next[at],
                    range.clone(),
                )
            };
            self.next_live[at] = any;
            if any {
                lit = true;
                record(&mut self.levels[row], &self.next[at], level);
            }
        }
        lit
    }

    /// Adds the blocks that emit `level` to `next`.
    ///
    /// One already lit more brightly may be added too: its neighbours are lit
    /// at least this much, so nothing spreads from it, and its own recorded
    /// level is kept.
    fn seed(&mut self, level: u8) {
        for seed in &self.seeds[usize::from(level)] {
            self.next[seed.row + 1][seed.z] |= seed.mask;
            self.next_live[seed.row + 1] = true;
            self.open[seed.row][seed.z] &= !seed.mask;
            let Some(z) = seed.z.checked_sub(CENTRE).filter(|z| *z < 16) else {
                continue;
            };
            let levels = &mut self.levels[seed.row];
            let lit = levels.iter().fold(0, |lit, rows| lit | rows[z]);
            let fresh = (seed.mask >> CENTRE) as u16 & !lit;
            for (bit, rows) in levels.iter_mut().enumerate() {
                if level >> bit & 1 != 0 {
                    rows[z] |= fresh;
                }
            }
        }
    }

    fn advance(&mut self) {
        std::mem::swap(&mut self.front, &mut self.next);
        std::mem::swap(&mut self.live, &mut self.next_live);
    }

    /// Turns the level bits of rows `first..last` into layers; the layers
    /// above them are `above`, those below them empty.
    fn pack(&self, first: usize, last: usize, above: &Layer) -> [Layer; LIGHT_LAYERS] {
        std::array::from_fn(|layer| {
            let start = layer * LAYER_ROWS;
            if start < first {
                Layer::Empty
            } else if start >= last {
                above.clone()
            } else {
                pack_layer(&self.levels[start..start + LAYER_ROWS])
            }
        })
    }
}

/// Clears the cells a dense slot holds (only those written) and marks it empty.
fn unload_dense(
    dense: &mut [FaceOcclusion],
    held: &mut usize,
    row_shapes: &[Vec<(u8, u8, FaceOcclusion)>],
) {
    if *held == NO_ROW {
        return;
    }
    for &(x, z, _) in &row_shapes[*held] {
        dense[usize::from(z) * SIDE + usize::from(x)] = FaceOcclusion::NONE;
    }
    *held = NO_ROW;
}

/// The z columns from which light of `level` still reaches the centre chunk.
fn reach(level: u8) -> std::ops::Range<usize> {
    let distance = usize::from(level) - 1;
    CENTRE - distance..CENTRE + 16 + distance
}

/// Row above the bottom of the world, or none in the layers outside it.
fn world_row(row: usize) -> Option<usize> {
    row.checked_sub(LAYER_ROWS).filter(|row| *row < HEIGHT)
}

/// One plane of the window from the bit rows of the nine chunks.
#[inline]
fn join<'a>(
    around: &[&'a Shade; REGION_CHUNKS],
    row: usize,
    rows: impl Fn(&'a Shade, usize) -> &'a Rows,
) -> Plane {
    let mut plane = DARK;
    for (slot, part) in plane.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let [west, middle, east] = [0, 1, 2].map(|dx| rows(around[slot * 3 + dx], row));
        for (z, word) in part.iter_mut().enumerate() {
            *word = u64::from(west[z]) | u64::from(middle[z]) << 16 | u64::from(east[z]) << 32;
        }
    }
    plane
}

/// Lights one plane from the planes below, at and above it (no directional shapes).
#[inline]
fn spread_row(
    [below, here, above]: [&Plane; 3],
    open: &mut Plane,
    out: &mut Plane,
    range: std::ops::Range<usize>,
) -> bool {
    let north = &here[range.start - 1..range.end - 1];
    let south = &here[range.start + 1..range.end + 1];
    let here = &here[range.clone()];
    let vertical = below[range.clone()].iter().zip(&above[range.clone()]);
    let sides = here.iter().zip(north.iter().zip(south));
    let target = open[range.clone()].iter_mut().zip(&mut out[range]);
    let mut any = 0;
    for (((open, out), (here, (north, south))), (below, above)) in target.zip(sides).zip(vertical) {
        let lit = (here << 1 | here >> 1 | north | south | below | above) & *open;
        *open &= !lit;
        *out = lit;
        any |= lit;
    }
    any != 0
}

/// Lights one plane touching directional partial blocks, masking each incoming
/// direction by its precomputed face-occlusion allow mask.
#[inline]
fn spread_row_shaped(
    [below, here, above]: [&Plane; 3],
    allow: &[Plane; 6],
    open: &mut Plane,
    out: &mut Plane,
    range: std::ops::Range<usize>,
) -> bool {
    let mut any = 0;
    for z in range {
        let from_west = (here[z] << 1) & allow[FROM_WEST][z];
        let from_east = (here[z] >> 1) & allow[FROM_EAST][z];
        let from_north = here[z - 1] & allow[FROM_NORTH][z];
        let from_south = here[z + 1] & allow[FROM_SOUTH][z];
        let from_below = below[z] & allow[FROM_BELOW][z];
        let from_above = above[z] & allow[FROM_ABOVE][z];
        let lit =
            (from_west | from_east | from_north | from_south | from_below | from_above) & open[z];
        open[z] &= !lit;
        out[z] = lit;
        any |= lit;
    }
    any != 0
}

/// Stores `level` for the centre blocks of a plane.
#[inline]
fn record(levels: &mut Levels, plane: &Plane, level: u8) {
    let centre = &plane[CENTRE..CENTRE + 16];
    for (bit, rows) in levels.iter_mut().enumerate() {
        if level >> bit & 1 != 0 {
            for (row, word) in rows.iter_mut().zip(centre) {
                *row |= (word >> CENTRE) as u16;
            }
        }
    }
}

/// The 16 blocks of a level-bit row as the lowest bits of 16 nibbles.
#[inline]
fn spread_bits(row: u16) -> u64 {
    let x = u64::from(row);
    let x = (x | x << 24) & 0x0000_00ff_0000_00ff;
    let x = (x | x << 12) & 0x000f_000f_000f_000f;
    let x = (x | x << 6) & 0x0303_0303_0303_0303;
    (x | x << 3) & 0x1111_1111_1111_1111
}

fn pack_layer(rows: &[Levels]) -> Layer {
    let (mut all, mut any) = (u16::MAX, 0);
    for word in rows.iter().flatten().flatten() {
        all &= word;
        any |= word;
    }
    if any == 0 {
        return Layer::Empty;
    }
    if all == u16::MAX {
        return Layer::Full;
    }
    let mut bytes = Box::new([0; LAYER_BYTES]);
    let words = bytes.as_chunks_mut::<8>().0;
    for (levels, words) in rows.iter().zip(words.as_chunks_mut::<16>().0) {
        for (z, word) in words.iter_mut().enumerate() {
            let nibbles =
                (0..LEVEL_BITS).fold(0, |sum, bit| sum | spread_bits(levels[bit][z]) << bit);
            *word = nibbles.to_le_bytes();
        }
    }
    Layer::Nibbles(bytes)
}
