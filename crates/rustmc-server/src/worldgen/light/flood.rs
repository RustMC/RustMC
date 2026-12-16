//! The flood fill: 48 blocks per machine word, one light level at a time.
//!
//! Why: light loses one level per step, so the blocks of level `n - 1` are
//! exactly the unlit neighbours of the blocks of level `n`. With x rows as
//! bits those neighbours are two shifts and four ORs for a whole row, with no
//! queue and no branch per block.
//! Done: skylight and block light for the centre of 3x3 chunks. Not done:
//! wider vector instructions, which would need unsafe calls.
//!
//! The window is 48x48 columns with the centre chunk at 16..32. Light of level
//! `n` can still reach the centre from `n - 1` blocks away, so the z range
//! shrinks by one on each side per level.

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
}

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

    /// Clears the rows `first..last` and marks what light can enter.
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
            let any = spread_row(
                [&self.front[at - 1], &self.front[at], &self.front[at + 1]],
                &mut self.open[row],
                &mut self.next[at],
                range.clone(),
            );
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

/// Lights one plane from the planes below, at and above it.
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
