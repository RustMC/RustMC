//! Invented block tables and terrain for the light and packet tests.
//!
//! Why: tests in the repository cannot use the official block data.

use crate::vanilla::feature::BlockTags;
pub use crate::worldgen::blocks::AIR;
use crate::worldgen::blocks::{BlockTable, State};
use crate::worldgen::chunk::{CELLS, HEIGHT, cell};

pub const STONE: State = 1;
pub const DIRT: State = 2;
pub const WATER: State = 3;
pub const ICE: State = 4;
pub const LAVA: State = 5;
pub const TORCH: State = 6;
pub const GLOWSTONE: State = 7;
pub const GLASS: State = 8;
pub const LICHEN: State = 9;
pub const MAGMA: State = 10;
pub const CAVE_AIR: State = 11;
pub const GRASS: State = 12;
/// First of the opaque filler states.
pub const ORE: State = 13;

/// The named states above followed by `fillers` opaque blocks.
pub fn table(fillers: u16) -> BlockTable {
    let named = [
        "air",
        "stone",
        "dirt",
        "water",
        "ice",
        "lava",
        "torch",
        "glowstone",
        "glass",
        "glow_lichen",
        "magma_block",
        "cave_air",
        "short_grass",
    ];
    let names = named
        .iter()
        .map(|name| format!("minecraft:{name}"))
        .chain((0..fillers).map(|index| format!("minecraft:filler_{index}")));
    let report: serde_json::Map<String, serde_json::Value> = names
        .enumerate()
        .map(|(id, name)| {
            let block = serde_json::json!({"states": [{"id": id, "default": true}]});
            (name, block)
        })
        .collect();
    BlockTable::from_report(&report.into(), BlockTags::default()).expect("table")
}

/// A small repeatable generator (xorshift).
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) % bound
    }
}

/// Hills around sea level over winding caves, with water, deep lava, ores,
/// plants and lichen; roughly what a surface chunk looks like.
pub fn terrain(chunk_x: i32, chunk_z: i32) -> Vec<State> {
    let mut random = Random(0x9e37_79b9 ^ (chunk_x as u64) << 32 ^ chunk_z as u64 | 1);
    let mut cells = vec![AIR; CELLS];
    for z in 0..16 {
        for x in 0..16 {
            let wx = f64::from(chunk_x * 16 + x as i32);
            let wz = f64::from(chunk_z * 16 + z as i32);
            let surface = 130.0 + 14.0 * (wx / 37.0).sin() * (wz / 29.0).cos();
            let surface = (surface + 3.0 * (wx / 7.0 + wz / 5.0).sin()) as usize;
            for row in 0..HEIGHT {
                let y = row as f64;
                let cave = (wx / 11.0 + (y / 13.0).sin() * 2.0).sin()
                    + (y / 9.0 + (wz / 15.0).cos()).sin()
                    + (wz / 12.0 + (wx / 17.0).sin()).cos();
                cells[cell(x, row, z)] = if row <= random.below(5) as usize {
                    STONE
                } else if row > surface {
                    match row {
                        0..=126 => WATER,
                        _ if row == surface + 1 && random.below(6) == 0 => GRASS,
                        _ => AIR,
                    }
                } else if cave > 1.75 && (row + 4 < surface || surface > 138) {
                    match row {
                        0..=10 => LAVA,
                        _ if random.below(90) == 0 => LICHEN,
                        _ => CAVE_AIR,
                    }
                } else if row + 4 > surface {
                    DIRT
                } else if random.below(40) == 0 {
                    ORE + random.below(12) as State
                } else {
                    STONE
                };
            }
        }
    }
    cells
}
