//! The body of the 26.3 chunk packet (id 46) from flat state arrays.
//!
//! Why: every chunk a player sees passes through here, so encoding must cost
//! a small part of generating it. States are numbered through one lookup
//! table per thread instead of being sorted or hashed, single-state sections
//! and rows are recognised first, and nothing is allocated per section.
//! Done: three heightmaps, section counts, block and biome containers, block
//! entities with what they show, sky and block light with masks.
//! What they show comes from the signs and, for the other kinds, from
//! `storage::shown`.
//! Sources: the field layout of RustMC's `crate::chunk_adapter`, which a 26.3
//! client accepts; minecraft.wiki `Java Edition protocol/Chunk format`
//! (fetched 2026-12-16) for the section counts: the fluid count includes
//! waterlogged blocks; a chunk of the official 26.3 server for the block
//! entities (docs/provenance/chunk-engine.md).

mod palette;

#[cfg(test)]
mod tests;

use palette::Numbering;

use super::blocks::{AIR, BlockTable, State};
use super::chunk::{BIOME_CELLS, COLUMNS, MIN_Y, SECTION_CELLS, SECTIONS};
use super::light::{ChunkLight, LAYER_BYTES, LIGHT_LAYERS, Layer, MAX_LEVEL};
use crate::chunk_adapter::{
    BIOME_PALETTE_MAX_BITS, BIOME_PALETTE_MIN_BITS, BLOCK_PALETTE_MAX_BITS, BLOCK_PALETTE_MIN_BITS,
    HEIGHTMAP_BITS, HeightmapKind as WireHeightmap, ceillog2,
};
use crate::java_wire::put_varint;
use crate::storage::nbt::write_network;
use crate::storage::shown::Shown;
use crate::storage::signs::Signs;
use crate::vanilla::feature::HeightmapKind;

/// Blocks along a side of a chunk and of a section.
const CHUNK_SIDE: i32 = 16;
const SECTION_SIDE: i32 = 16;
/// The end tag, in the place of a block entity's data.
const NO_DATA: u8 = 0;
/// Biome cells of one section.
const SECTION_BIOMES: usize = BIOME_CELLS / SECTIONS;
/// The heightmaps a client expects, in packet order.
const HEIGHTMAPS: [(HeightmapKind, WireHeightmap); 3] = [
    (HeightmapKind::WorldSurface, WireHeightmap::WorldSurface),
    (HeightmapKind::MotionBlocking, WireHeightmap::MotionBlocking),
    (
        HeightmapKind::MotionBlockingNoLeaves,
        WireHeightmap::MotionBlockingNoLeaves,
    ),
];
/// Two blocks of the brightest level.
const FULL_BYTE: u8 = MAX_LEVEL << 4 | MAX_LEVEL;
/// Room for the section data of most chunks.
const TYPICAL_SECTION_BYTES: usize = 64 * 1024;

/// Registry sizes and buffers reused from chunk to chunk.
#[derive(Debug)]
pub struct EncodeScratch {
    states: Numbering,
    biomes: Numbering,
    /// Bits of an entry that names a state or biome directly.
    state_bits: usize,
    biome_bits: usize,
    sections: Vec<u8>,
    /// The entries of the block entity list and how many there are.
    entities: Vec<u8>,
    entity_count: u32,
    tops: [[u16; COLUMNS]; HEIGHTMAPS.len()],
}

impl EncodeScratch {
    /// `biome_count` is the size of the biome registry sent to the client,
    /// from which it derives the width of unpaletted biome sections.
    pub fn new(blocks: &BlockTable, biome_count: usize) -> Self {
        Self {
            states: Numbering::new(blocks.len()),
            biomes: Numbering::new(biome_count),
            state_bits: ceillog2(blocks.len() as u32),
            biome_bits: ceillog2(biome_count as u32),
            sections: Vec::with_capacity(TYPICAL_SECTION_BYTES),
            entities: Vec::new(),
            entity_count: 0,
            tops: [[0; COLUMNS]; HEIGHTMAPS.len()],
        }
    }
}

/// Appends the packet body of the chunk at chunk coordinates `x`, `z`.
///
/// `cells` are all blocks in [`super::chunk::cell`] order and `biomes` the
/// network ids in [`super::chunk::biome_cell`] order. `signs` is what is
/// written on the signs among them, `shown` what other block entities show.
#[allow(clippy::too_many_arguments)]
pub fn encode(
    blocks: &BlockTable,
    x: i32,
    z: i32,
    cells: &[State],
    biomes: &[u16],
    signs: &Signs,
    shown: &Shown,
    light: &ChunkLight,
    scratch: &mut EncodeScratch,
    out: &mut Vec<u8>,
) {
    out.extend_from_slice(&x.to_be_bytes());
    out.extend_from_slice(&z.to_be_bytes());
    heightmaps(blocks, cells, &mut scratch.tops);
    put_varint(HEIGHTMAPS.len() as u32, out);
    for ((_, kind), tops) in HEIGHTMAPS.iter().zip(&scratch.tops) {
        put_varint(kind.protocol_id(), out);
        let words = COLUMNS.div_ceil(u64::BITS as usize / HEIGHTMAP_BITS);
        put_varint(words as u32, out);
        palette::put_packed(tops, HEIGHTMAP_BITS, out);
    }

    scratch.sections.clear();
    scratch.entities.clear();
    scratch.entity_count = 0;
    // The sections above the last one given are sky.
    let sections = cells
        .as_chunks::<SECTION_CELLS>()
        .0
        .iter()
        .chain(std::iter::repeat(&[AIR; SECTION_CELLS]));
    let biomes = biomes.as_chunks::<SECTION_BIOMES>().0;
    for (index, (cells, biomes)) in sections.zip(biomes).enumerate() {
        if section(blocks, cells, biomes, scratch) {
            let first = (
                x * CHUNK_SIDE,
                index as i32 * SECTION_SIDE + MIN_Y,
                z * CHUNK_SIDE,
            );
            block_entities(blocks, cells, first, signs, shown, scratch);
        }
    }
    put_varint(scratch.sections.len() as u32, out);
    out.extend_from_slice(&scratch.sections);

    put_varint(scratch.entity_count, out);
    out.extend_from_slice(&scratch.entities);
    put_light(light, out);
}

/// One above the highest counted row of every column, zero without any.
fn heightmaps(blocks: &BlockTable, cells: &[State], tops: &mut [[u16; COLUMNS]; HEIGHTMAPS.len()]) {
    *tops = [[0; COLUMNS]; HEIGHTMAPS.len()];
    let mut missing = HEIGHTMAPS.len() * COLUMNS;
    let layers = cells.as_chunks::<COLUMNS>().0;
    for (row, layer) in layers.iter().enumerate().rev() {
        // Most rows above the terrain are nothing but air.
        if layer.iter().fold(0, |any, state| any | (state ^ AIR)) == 0 {
            continue;
        }
        for (column, state) in layer.iter().enumerate() {
            // The surface is the highest of the three maps and the one
            // without leaves the lowest, so these two tests settle most
            // blocks above and below them.
            if *state == AIR || tops[HEIGHTMAPS.len() - 1][column] != 0 {
                continue;
            }
            for ((kind, _), tops) in HEIGHTMAPS.iter().zip(tops.iter_mut()) {
                if tops[column] == 0 && blocks.in_heightmap(*state, *kind) {
                    tops[column] = row as u16 + 1;
                    missing -= 1;
                }
            }
        }
        if missing == 0 {
            break;
        }
    }
}

/// Appends one section; `true` if one of its blocks has a block entity.
fn section(
    blocks: &BlockTable,
    cells: &[State; SECTION_CELLS],
    biomes: &[u16; SECTION_BIOMES],
    scratch: &mut EncodeScratch,
) -> bool {
    let out = &mut scratch.sections;
    let (mut non_air, mut fluid) = (SECTION_CELLS, 0);
    let mut has_entities = false;
    scratch.states.number(cells);
    for (number, state) in scratch.states.palette().iter().enumerate() {
        has_entities |= blocks.block_entity(*state).is_some();
        let (air, wet) = (blocks.is_air(*state), blocks.has_fluid(*state));
        if air || wet {
            let count = scratch.states.count(number);
            non_air -= if air { count } else { 0 };
            fluid += if wet { count } else { 0 };
        }
    }
    out.extend_from_slice(&(non_air as u16).to_be_bytes());
    out.extend_from_slice(&(fluid as u16).to_be_bytes());
    let paletted = BLOCK_PALETTE_MIN_BITS..=BLOCK_PALETTE_MAX_BITS;
    scratch
        .states
        .put_container(cells, paletted, scratch.state_bits, out);
    scratch.biomes.number(biomes);
    let paletted = BIOME_PALETTE_MIN_BITS..=BIOME_PALETTE_MAX_BITS;
    scratch
        .biomes
        .put_container(biomes, paletted, scratch.biome_bits, out);
    has_entities
}

/// Appends the block entities of one section, whose first block is `first`: the
/// place in the chunk, the type and what it shows, or nothing.
fn block_entities(
    blocks: &BlockTable,
    cells: &[State; SECTION_CELLS],
    first: (i32, i32, i32),
    signs: &Signs,
    shown: &Shown,
    scratch: &mut EncodeScratch,
) {
    let out = &mut scratch.entities;
    for (cell, state) in cells.iter().enumerate() {
        let Some(kind) = blocks.block_entity(*state) else {
            continue;
        };
        let cell = cell as i32;
        let (x, z) = (cell % CHUNK_SIDE, cell / CHUNK_SIDE % CHUNK_SIDE);
        let y = first.1 + cell / (CHUNK_SIDE * CHUNK_SIDE);
        out.push((x << 4 | z) as u8);
        out.extend_from_slice(&(y as i16).to_be_bytes());
        put_varint(kind, out);
        let at = (first.0 + x, y, first.2 + z);
        let tag = match signs.get(&at) {
            Some(sign) => Some(sign.client_tag()),
            None => shown.tag(at),
        };
        match tag {
            Some(tag) => write_network(&tag, out),
            None => out.push(NO_DATA),
        }
        scratch.entity_count += 1;
    }
}

/// The light part: which layers are sent and which are dark, for sky and
/// block light, then the bytes of the sent ones from the bottom up.
fn put_light(light: &ChunkLight, out: &mut Vec<u8>) {
    let dark = [&light.sky, &light.block].map(|layers| {
        layers.iter().enumerate().fold(0u64, |mask, (bit, layer)| {
            mask | u64::from(*layer == Layer::Empty) << bit
        })
    });
    let all = (1 << LIGHT_LAYERS) - 1;
    for mask in dark.map(|dark| all & !dark).into_iter().chain(dark) {
        put_bit_set(mask, out);
    }
    for (layers, dark) in [&light.sky, &light.block].into_iter().zip(dark) {
        put_varint(LIGHT_LAYERS as u32 - dark.count_ones(), out);
        for layer in layers {
            match layer {
                Layer::Empty => continue,
                Layer::Full => {
                    put_varint(LAYER_BYTES as u32, out);
                    out.resize(out.len() + LAYER_BYTES, FULL_BYTE);
                }
                Layer::Nibbles(bytes) => {
                    put_varint(LAYER_BYTES as u32, out);
                    out.extend_from_slice(bytes.as_slice());
                }
            }
        }
    }
}

/// A 26.3 bit set: a byte count and the little-endian bytes up to the highest
/// set bit.
fn put_bit_set(mask: u64, out: &mut Vec<u8>) {
    let length = (u64::BITS - mask.leading_zeros()).div_ceil(u8::BITS);
    put_varint(length, out);
    out.extend_from_slice(&mask.to_le_bytes()[..length as usize]);
}
