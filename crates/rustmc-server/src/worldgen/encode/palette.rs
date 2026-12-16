//! Paletted containers: numbering the values of a section and packing them.
//!
//! Why: a section has few distinct values out of tens of thousands, and
//! finding them is the bulk of encoding a chunk. A table with one entry per
//! possible value answers "seen in this section, and as which number" with
//! one read; stamping entries with a section counter makes clearing it free.
//! Done: single-value, paletted and direct containers of any width. Not done:
//! nothing known.
//! Sources: minecraft.wiki `Java Edition protocol/Chunk format` (fetched
//! 2026-12-16) for the container forms and for entries never crossing words.

use std::ops::RangeInclusive;

use crate::chunk_adapter::{SECTION_CELLS, ceillog2};
use crate::java_wire::put_varint;

/// Cells handled together when they hold one value.
const RUN: usize = 16;
/// Bits of a stamp that hold the number; the section counter is above them.
const NUMBER_BITS: u32 = 16;

/// Numbers the distinct values of one section in order of appearance.
#[derive(Debug)]
pub(super) struct Numbering {
    /// Per value: the section it was last seen in and its number there.
    stamps: Vec<u32>,
    section: u32,
    palette: Vec<u16>,
    /// Number of each cell; unused when the palette has one value.
    numbers: Box<[u16; SECTION_CELLS]>,
    cells: usize,
}

impl Numbering {
    /// `values` is how many different values exist.
    pub fn new(values: usize) -> Self {
        Self {
            stamps: vec![0; values],
            section: 0,
            palette: Vec::new(),
            numbers: Box::new([0; SECTION_CELLS]),
            cells: 0,
        }
    }

    /// The distinct values of the last section.
    pub fn palette(&self) -> &[u16] {
        &self.palette
    }

    /// Reads a section of at most [`SECTION_CELLS`] values, a multiple of
    /// [`RUN`].
    pub fn number(&mut self, values: &[u16]) {
        self.palette.clear();
        self.cells = values.len();
        let Some(first) = values.first() else {
            return;
        };
        if uniform(values, *first) {
            self.palette.push(*first);
            return;
        }
        self.section += 1;
        if self.section >> (u32::BITS - NUMBER_BITS) != 0 {
            self.stamps.fill(0);
            self.section = 1;
        }
        let runs = values.as_chunks::<RUN>().0;
        for (run, numbers) in runs.iter().zip(self.numbers.as_chunks_mut::<RUN>().0) {
            if uniform(run, run[0]) {
                *numbers =
                    [number_of(run[0], self.section, &mut self.stamps, &mut self.palette); RUN];
                continue;
            }
            for (value, number) in run.iter().zip(numbers) {
                *number = number_of(*value, self.section, &mut self.stamps, &mut self.palette);
            }
        }
    }

    /// How many cells of the last section hold the palette entry `number`.
    pub fn count(&self, number: usize) -> usize {
        if self.palette.len() == 1 {
            return self.cells;
        }
        let runs = self.numbers[..self.cells].as_chunks::<RUN>().0;
        runs.iter()
            .map(|run| {
                let equal = run.iter().map(|n| u16::from(usize::from(*n) == number));
                usize::from(equal.sum::<u16>())
            })
            .sum()
    }

    /// Writes the container of the last section, whose values are `values`.
    /// Palettes may use the widths `paletted`; beyond them every cell is
    /// written as itself in `direct_bits`.
    pub fn put_container(
        &self,
        values: &[u16],
        paletted: RangeInclusive<usize>,
        direct_bits: usize,
        out: &mut Vec<u8>,
    ) {
        if let [only] = self.palette[..] {
            out.push(0);
            put_varint(u32::from(only), out);
            return;
        }
        let bits = ceillog2(self.palette.len() as u32).max(*paletted.start());
        if bits > *paletted.end() {
            out.push(direct_bits as u8);
            put_packed(values, direct_bits, out);
            return;
        }
        out.push(bits as u8);
        put_varint(self.palette.len() as u32, out);
        for value in &self.palette {
            put_varint(u32::from(*value), out);
        }
        put_packed(&self.numbers[..self.cells], bits, out);
    }
}

#[inline]
fn uniform(values: &[u16], first: u16) -> bool {
    // Whole chunks at a time, so that mixed sections stop at the first one.
    values
        .chunks(RUN * RUN)
        .all(|part| part.iter().fold(0, |diff, value| diff | (value ^ first)) == 0)
}

#[inline]
fn number_of(value: u16, section: u32, stamps: &mut [u32], palette: &mut Vec<u16>) -> u16 {
    let stamp = &mut stamps[usize::from(value)];
    if *stamp >> NUMBER_BITS != section {
        *stamp = section << NUMBER_BITS | palette.len() as u32;
        palette.push(value);
    }
    *stamp as u16
}

/// Packs values of `bits` each into big-endian words, as many as fit whole,
/// the first in the lowest bits.
pub(super) fn put_packed(values: &[u16], bits: usize, out: &mut Vec<u8>) {
    // The common widths get their own loops with constant shifts.
    match bits {
        4 => pack::<16>(values, bits, out),
        5 => pack::<12>(values, bits, out),
        6 => pack::<10>(values, bits, out),
        16 => pack::<4>(values, bits, out),
        _ => {
            for part in values.chunks(u64::BITS as usize / bits) {
                out.extend_from_slice(&word(part, bits).to_be_bytes());
            }
        }
    }
}

fn pack<const PER_WORD: usize>(values: &[u16], bits: usize, out: &mut Vec<u8>) {
    let (parts, rest) = values.as_chunks::<PER_WORD>();
    let start = out.len();
    out.resize(start + parts.len() * size_of::<u64>(), 0);
    let words = out[start..].as_chunks_mut::<{ size_of::<u64>() }>().0;
    for (bytes, part) in words.iter_mut().zip(parts) {
        *bytes = word(part, bits).to_be_bytes();
    }
    if !rest.is_empty() {
        out.extend_from_slice(&word(rest, bits).to_be_bytes());
    }
}

#[inline]
fn word(values: &[u16], bits: usize) -> u64 {
    values
        .iter()
        .rev()
        .fold(0, |word, value| word << bits | u64::from(*value))
}
