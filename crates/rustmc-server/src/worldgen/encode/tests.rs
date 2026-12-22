//! Decodes packets back and compares them with the blocks they came from and
//! with `crate::chunk_adapter`, whose packets a 26.3 client accepts.
//!
//! Why: a wrong byte in a chunk disconnects the player.

use std::time::Instant;

use super::*;
use crate::chunk_adapter::{
    RegistryTables, SUPPORTED_PROTOCOL, SUPPORTED_VERSION, VanillaChunk, encode_chunk_body,
};
use crate::java_wire::read_varint;
use crate::storage::nbt::{Tag, parse_network};
use crate::storage::signs::{Sign, SignKind};
use crate::worldgen::chunk::{CELLS, HEIGHT, without_sky};
use crate::worldgen::light::fixture::*;
use crate::worldgen::light::{LightScratch, light};

/// Invented registry size, 7 bits wide like the real one.
const BIOMES: usize = 100;

struct Wire<'a>(&'a [u8]);

impl<'a> Wire<'a> {
    fn take(&mut self, count: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        taken
    }

    fn varint(&mut self) -> usize {
        let (value, length) = read_varint(self.0).expect("valid").expect("complete");
        self.take(length);
        value as usize
    }

    fn short(&mut self) -> usize {
        usize::from(u16::from_be_bytes(self.take(2).try_into().expect("short")))
    }

    fn packed(&mut self, count: usize, bits: usize) -> Vec<u16> {
        let per_word = 64 / bits;
        let mut values = Vec::new();
        for _ in 0..count.div_ceil(per_word) {
            let word = u64::from_be_bytes(self.take(8).try_into().expect("word"));
            values.extend((0..per_word).map(|i| (word >> (i * bits) & ((1 << bits) - 1)) as u16));
        }
        values.truncate(count);
        values
    }

    fn container(&mut self, count: usize, max_bits: usize) -> (usize, Vec<u16>) {
        let bits = usize::from(self.take(1)[0]);
        if bits == 0 {
            return (0, vec![self.varint() as u16; count]);
        }
        if bits > max_bits {
            return (bits, self.packed(count, bits));
        }
        let palette: Vec<u16> = (0..self.varint()).map(|_| self.varint() as u16).collect();
        let numbers = self.packed(count, bits);
        let values = numbers.iter().map(|n| palette[usize::from(*n)]).collect();
        (bits, values)
    }

    fn bit_set(&mut self) -> u64 {
        let length = self.varint();
        let bytes = self.take(length);
        assert_ne!(bytes.last(), Some(&0), "bit sets end at their highest bit");
        bytes.iter().rev().fold(0, |m, b| m << 8 | u64::from(*b))
    }
}

#[derive(Debug, Default, PartialEq)]
struct Decoded {
    /// Place in the chunk (x and z), y, type and data of each block entity.
    entities: Vec<(u8, i16, usize, Option<Tag>)>,
    x: i32,
    z: i32,
    heightmaps: Vec<(usize, Vec<u16>)>,
    /// Non-air and fluid counts.
    counts: Vec<(usize, usize)>,
    /// Entry widths of the block and biome containers.
    bits: Vec<(usize, usize)>,
    states: Vec<u16>,
    biomes: Vec<u16>,
    masks: [u64; 4],
    layers: [Vec<Vec<u8>>; 2],
}

fn decode(body: &[u8]) -> Decoded {
    let wire = &mut Wire(body);
    let mut decoded = Decoded {
        x: i32::from_be_bytes(wire.take(4).try_into().expect("int")),
        z: i32::from_be_bytes(wire.take(4).try_into().expect("int")),
        ..Default::default()
    };
    for _ in 0..wire.varint() {
        let kind = wire.varint();
        assert_eq!(wire.varint(), 37, "words of a heightmap");
        decoded.heightmaps.push((kind, wire.packed(256, 9)));
    }
    let length = wire.varint();
    let data = &mut Wire(wire.take(length));
    for _ in 0..SECTIONS {
        decoded.counts.push((data.short(), data.short()));
        let (block_bits, states) = data.container(4096, 8);
        let (biome_bits, biomes) = data.container(64, 3);
        decoded.bits.push((block_bits, biome_bits));
        decoded.states.extend(states);
        decoded.biomes.extend(biomes);
    }
    assert!(data.0.is_empty(), "section data is used up");
    for _ in 0..wire.varint() {
        let (place, y) = (wire.take(1)[0], wire.short() as u16 as i16);
        let kind = wire.varint();
        let (data, length) = parse_network(wire.0).expect("NBT");
        wire.take(length);
        decoded.entities.push((place, y, kind, data));
    }
    decoded.masks = std::array::from_fn(|_| wire.bit_set());
    for layers in &mut decoded.layers {
        for _ in 0..wire.varint() {
            assert_eq!(wire.varint(), 2048);
            layers.push(wire.take(2048).to_vec());
        }
    }
    assert!(wire.0.is_empty(), "the packet is used up");
    decoded
}

fn lit(blocks: &BlockTable, cells: &[State]) -> ChunkLight {
    light(blocks, [cells; 9], &mut LightScratch::new())
}

/// Encodes, decodes and checks every field against its definition.
fn round_trip(
    blocks: &BlockTable,
    cells: &[State],
    biomes: &[u16],
    scratch: &mut EncodeScratch,
) -> Decoded {
    let light = lit(blocks, cells);
    let mut body = vec![0xaa];
    encode(
        blocks,
        -3,
        70_000,
        cells,
        biomes,
        &Signs::new(),
        &Default::default(),
        &light,
        scratch,
        &mut body,
    );
    assert_eq!(body[0], 0xaa, "encoding appends");
    let decoded = decode(&body[1..]);
    assert_eq!((decoded.x, decoded.z), (-3, 70_000));
    assert!(decoded.states == cells, "blocks");
    assert_eq!(decoded.biomes, biomes);
    assert_eq!(decoded.entities, []);
    for (section, cells) in cells.chunks(4096).enumerate() {
        let non_air = cells.iter().filter(|s| !blocks.is_air(**s)).count();
        let fluid = cells.iter().filter(|s| blocks.has_fluid(**s)).count();
        assert_eq!(decoded.counts[section], (non_air, fluid));
    }
    let kinds = [
        (1, HeightmapKind::WorldSurface),
        (4, HeightmapKind::MotionBlocking),
        (5, HeightmapKind::MotionBlockingNoLeaves),
    ];
    for ((id, kind), (sent, tops)) in kinds.into_iter().zip(&decoded.heightmaps) {
        assert_eq!(id, *sent);
        for (column, top) in tops.iter().enumerate() {
            let expected = (0..HEIGHT)
                .rev()
                .find(|row| blocks.in_heightmap(cells[row * 256 + column], kind))
                .map_or(0, |row| row + 1);
            assert_eq!(usize::from(*top), expected, "{kind:?} column {column}");
        }
    }
    for (kind, layers) in [&light.sky, &light.block].into_iter().enumerate() {
        let (sent, dark) = (decoded.masks[kind], decoded.masks[kind + 2]);
        assert_eq!(
            sent ^ dark,
            (1 << LIGHT_LAYERS) - 1,
            "each layer is in one mask"
        );
        assert_eq!(sent.count_ones() as usize, decoded.layers[kind].len());
        let mut bytes = decoded.layers[kind].iter();
        for (bit, layer) in layers.iter().enumerate() {
            let data = if sent >> bit & 1 != 0 {
                bytes.next()
            } else {
                None
            };
            for cell in 0..4096 {
                let level = data.map_or(0, |b| b[cell / 2] >> (cell % 2 * 4) & 15);
                assert_eq!(level, layer.level(cell));
            }
        }
    }
    decoded
}

#[test]
fn a_chunk_without_its_sky_gives_the_same_packet() {
    let blocks = table(12);
    let scratch = &mut EncodeScratch::new(&blocks, BIOMES);
    let cells = terrain(2, 5);
    let short = without_sky(&cells);
    assert!(short.len() < cells.len());
    let light = lit(&blocks, &cells);
    let [full, short] = [cells, short].map(|cells| {
        let mut body = Vec::new();
        let (signs, shown) = (Signs::new(), Default::default());
        let biomes = biome_pattern(3);
        encode(
            &blocks, 1, 2, &cells, &biomes, &signs, &shown, &light, scratch, &mut body,
        );
        body
    });
    assert!(full == short);
}

fn biome_pattern(kinds: u16) -> Vec<u16> {
    (0..BIOME_CELLS as u16)
        .map(|i| i % kinds * 7 % BIOMES as u16)
        .collect()
}

#[test]
fn terrain_round_trips() {
    let blocks = table(12);
    let scratch = &mut EncodeScratch::new(&blocks, BIOMES);
    for kinds in [1, 2, 3, 8, 9, 40] {
        let cells = terrain(i32::from(kinds), 5);
        round_trip(&blocks, &cells, &biome_pattern(kinds), scratch);
    }
}

#[test]
fn every_palette_size_uses_the_expected_width() {
    let blocks = table(40_000);
    let scratch = &mut EncodeScratch::new(&blocks, BIOMES);
    let sizes = [
        (1, 0),
        (2, 4),
        (16, 4),
        (17, 5),
        (32, 5),
        (33, 6),
        (65, 7),
        (129, 8),
        (256, 8),
        (257, 16),
        (4096, 16),
    ];
    let mut cells = vec![AIR; CELLS];
    for ((size, _), section) in sizes.iter().zip(cells.chunks_mut(4096)) {
        for (index, state) in section.iter_mut().enumerate() {
            *state = ORE + (index % size * 9) as State;
        }
    }
    let decoded = round_trip(&blocks, &cells, &biome_pattern(1), scratch);
    for ((size, bits), (sent, _)) in sizes.iter().zip(&decoded.bits) {
        assert_eq!(bits, sent, "{size} states");
    }
    for (kinds, bits) in [(1, 0), (2, 1), (3, 2), (8, 3), (9, 7)] {
        let decoded = round_trip(&blocks, &cells, &biome_pattern(kinds), scratch);
        assert_eq!(decoded.bits[0].1, bits, "{kinds} biomes");
    }
}

#[test]
fn numbering_survives_the_section_counter_wrapping() {
    let blocks = table(12);
    let mut numbering = Numbering::new(blocks.len());
    let mut values = [STONE; 16];
    for round in 0..70_000usize {
        values[round % 16] = DIRT + (round % 3) as State;
        numbering.number(&values);
        let mut wire = Vec::new();
        numbering.put_container(&values, 4..=8, 16, &mut wire);
        assert_eq!(Wire(&wire).container(16, 8).1, values);
        values[round % 16] = STONE;
    }
}

/// The same chunk through the encoder a real client has accepted. Its
/// classification is by name only, so this uses blocks both agree on; light
/// is skipped because the old encoder has vertical skylight only.
#[test]
fn layout_and_contents_match_the_chunk_adapter() {
    let blocks = table(12);
    let cells: Vec<State> = terrain(2, 2)
        .into_iter()
        .map(|state| if state == GRASS { AIR } else { state })
        .collect();
    let biomes = biome_pattern(9);
    let names = (0..blocks.len()).map(|id| (blocks.key(id as State), id as u32));
    let biome_names = (0..BIOMES).map(|id| (format!("minecraft:biome_{id}"), id as u32));
    let tables = RegistryTables::new(
        SUPPORTED_VERSION,
        SUPPORTED_PROTOCOL,
        blocks.len() as u32,
        BIOMES as u32,
        names,
        biome_names,
    )
    .expect("tables");
    let widen = |values: &[u16]| values.iter().map(|v| u32::from(*v)).collect();
    let chunk = VanillaChunk::new(-3, 70_000, widen(&cells), widen(&biomes)).expect("chunk");
    let old = decode(&encode_chunk_body(&chunk, &tables).expect("old encoder"));
    let mut new = round_trip(
        &blocks,
        &cells,
        &biomes,
        &mut EncodeScratch::new(&blocks, BIOMES),
    );
    new.masks = old.masks;
    new.layers = old.layers.clone();
    assert!(new == old, "everything but light agrees");
}

#[test]
#[ignore = "a measurement; run with --release --nocapture"]
fn encode_speed() {
    // As many states as 26.3 has, so that the lookup table has its real size.
    let blocks = table(35_710);
    let scratch = &mut EncodeScratch::new(&blocks, BIOMES);
    let biomes = biome_pattern(2);
    let chunks: Vec<_> = (0..64)
        .map(|i| {
            let cells = terrain(i % 8, i / 8);
            let light = lit(&blocks, &cells);
            (cells, light)
        })
        .collect();
    let mut out = Vec::new();
    let mut best = f64::MAX;
    for _ in 0..50 {
        let start = Instant::now();
        for (cells, light) in &chunks {
            out.clear();
            encode(
                &blocks,
                1,
                2,
                cells,
                &biomes,
                &Signs::new(),
                &Default::default(),
                light,
                scratch,
                &mut out,
            );
            std::hint::black_box(&out);
        }
        best = best.min(start.elapsed().as_secs_f64() / chunks.len() as f64);
    }
    println!(
        "ms per chunk: encode {:.3}, {} bytes",
        best * 1e3,
        out.len()
    );
}

#[test]
fn chests_and_signs_are_listed_as_block_entities() {
    let states = ["air", "stone", "chest", "oak_sign", "bookshelf"];
    let report: serde_json::Map<String, serde_json::Value> = states
        .iter()
        .enumerate()
        .map(|(id, name)| {
            let block = serde_json::json!({"states": [{"id": id, "default": true}]});
            (format!("minecraft:{name}"), block)
        })
        .collect();
    let mut blocks = BlockTable::from_report(&report.into(), Default::default()).expect("table");
    let number = |name: &str| match name {
        "minecraft:chest" => Some(1),
        "minecraft:sign" => Some(7),
        _ => None,
    };
    blocks.number_block_entities(number).expect("numbers");
    let mut cells = vec![AIR; CELLS];
    let at = |x: i32, y: i32, z: i32| {
        crate::worldgen::chunk::cell(x as usize, (y - MIN_Y) as usize, z as usize)
    };
    cells[at(3, -64, 5)] = 2;
    cells[at(15, 319, 0)] = 3;
    cells[at(0, 70, 15)] = 3;
    cells[at(1, 70, 15)] = 4;
    let mut written = Sign::blank(SignKind::Sign);
    written
        .front
        .write(["Hi".to_owned(), String::new(), String::new(), String::new()]);
    // The chunk is at -2, 1, so its first block is at -32, 16.
    let signs = Signs::from([((-32, 70, 31), written.clone())]);
    let mut body = Vec::new();
    let light = lit(&blocks, &cells);
    let mut scratch = EncodeScratch::new(&blocks, BIOMES);
    let biomes = vec![0; BIOME_CELLS];
    encode(
        &blocks,
        -2,
        1,
        &cells,
        &biomes,
        &signs,
        &Default::default(),
        &light,
        &mut scratch,
        &mut body,
    );
    assert_eq!(
        decode(&body).entities,
        [
            (0x35, -64, 1, None),
            (0x0f, 70, 7, Some(written.client_tag())),
            (0xf0, 319, 7, None),
        ]
    );
}
