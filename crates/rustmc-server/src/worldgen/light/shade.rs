//! What the light flood needs to know about one chunk, as bit rows.
//!
//! Why: the flood works on rows of bits, and each chunk takes part in the
//! light of nine chunks, so reading its blocks once and keeping 24 KiB of
//! bits saves eight further passes over 96,000 blocks.
//! Done: opaque and dimming rows, emitting rows, sparse directional face
//! occlusion for partial blocks (slabs, stairs, farmland, dirt paths, snow
//! layers), and the highest dimming or shaped row.

use super::occlusion::FaceOcclusion;
use crate::worldgen::blocks::{BlockTable, State};
use crate::worldgen::chunk::{COLUMNS, HEIGHT};

/// One block layer of a chunk: a 16-bit word of x per z.
pub(super) type Rows = [u16; 16];

const CLEAR: Rows = [0; 16];

/// Blocks of one x row that emit the same level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Emitters {
    /// Row above the bottom of the world.
    pub row: u16,
    pub z: u8,
    pub level: u8,
    /// Which x emit.
    pub mask: u16,
}

/// One cell with directional light occlusion (slab, stair, farmland, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ShapedCell {
    pub row: u16,
    pub z: u8,
    pub x: u8,
    pub shape: FaceOcclusion,
}

/// One chunk's light-relevant blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shade {
    /// Blocks that let no light in, per row from the bottom of the world.
    pub(super) opaque: Vec<Rows>,
    /// Blocks that skylight cannot cross without loss.
    pub(super) dim: Vec<Rows>,
    /// Number of rows up to and including the highest dimming or shaped block.
    pub(super) top: usize,
    pub(super) emitters: Vec<Emitters>,
    /// Sparse list of cells with directional face occlusion.
    pub(super) shaped: Vec<ShapedCell>,
}

impl Shade {
    /// Reads a finished chunk in [`crate::worldgen::chunk::cell`] order.
    pub fn of(blocks: &BlockTable, cells: &[State]) -> Self {
        let mut shade = Self {
            opaque: vec![CLEAR; HEIGHT],
            dim: vec![CLEAR; HEIGHT],
            top: 0,
            emitters: Vec::new(),
            shaped: Vec::new(),
        };
        let layers = cells.as_chunks::<COLUMNS>().0;
        let rows = shade.opaque.iter_mut().zip(&mut shade.dim);
        for (row, (layer, (opaque, dim))) in layers.iter().zip(rows).enumerate() {
            let mut shaded = 0;
            let mut any_shaped = false;
            for (z, line) in layer.as_chunks::<16>().0.iter().enumerate() {
                let (full, some, glowing, shaped) = classify(blocks, line);
                opaque[z] = full;
                dim[z] = some;
                shaded |= some;
                if glowing {
                    emitters(blocks, line, row as u16, z as u8, &mut shade.emitters);
                }
                if shaped {
                    any_shaped = true;
                    collect_shaped(blocks, line, row as u16, z as u8, &mut shade.shaped);
                }
            }
            if shaded != 0 || any_shaped {
                shade.top = row + 1;
            }
        }
        shade
    }
}

/// Opaque bits, dimming bits, whether anything glows, and whether anything is shaped.
#[inline]
fn classify(blocks: &BlockTable, line: &[State; 16]) -> (u16, u16, bool, bool) {
    let first = line[0];
    // Most rows of real terrain are a single state.
    if line.iter().fold(0, |diff, state| diff | (state ^ first)) == 0 {
        let opacity = blocks.opacity(first);
        let all = |on: bool| if on { u16::MAX } else { 0 };
        return (
            all(opacity == super::MAX_LEVEL),
            all(opacity != 0),
            blocks.emission(first) != 0,
            blocks.occlusion(first).is_shaped(),
        );
    }
    let (mut full, mut some, mut glow, mut shaped) = (0, 0, 0, false);
    for (x, state) in line.iter().enumerate() {
        let opacity = blocks.opacity(*state);
        full |= u16::from(opacity == super::MAX_LEVEL) << x;
        some |= u16::from(opacity != 0) << x;
        glow |= blocks.emission(*state);
        shaped |= blocks.occlusion(*state).is_shaped();
    }
    (full, some, glow != 0, shaped)
}

/// Records the emitting blocks of one row, grouped by level.
fn emitters(blocks: &BlockTable, line: &[State; 16], row: u16, z: u8, out: &mut Vec<Emitters>) {
    let start = out.len();
    for (x, state) in line.iter().enumerate() {
        let level = blocks.emission(*state);
        if level == 0 {
            continue;
        }
        match out[start..].iter_mut().find(|e| e.level == level) {
            Some(found) => found.mask |= 1 << x,
            None => out.push(Emitters {
                row,
                z,
                level,
                mask: 1 << x,
            }),
        }
    }
}

/// Records cells with directional face occlusion in one x row.
fn collect_shaped(
    blocks: &BlockTable,
    line: &[State; 16],
    row: u16,
    z: u8,
    out: &mut Vec<ShapedCell>,
) {
    for (x, state) in line.iter().enumerate() {
        let shape = blocks.occlusion(*state);
        if shape.is_shaped() {
            out.push(ShapedCell {
                row,
                z,
                x: x as u8,
                shape,
            });
        }
    }
}
