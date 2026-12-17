//! Directional face occlusion for partial blocks (slabs, stairs, farmland,
//! dirt paths, and snow layers).
//!
//! Why: slabs and stairs are not full opaque cubes, yet they block sky and
//! block light across whichever faces their geometry covers — including when
//! two adjacent partial blocks together close the shared face (such as a
//! bottom slab beside a top slab).
//!
//! Model: each of the 6 faces (`Down`, `Up`, `North`, `South`, `West`, `East`)
//! is represented as a 4-bit 2x2 quadrant coverage mask in shared world-axis
//! coordinates:
//! - `Down` / `Up` (`Y` plane): bit `(oz << 1) | ox` (`NW, NE, SW, SE`).
//! - `North` / `South` (`Z` plane): bit `(oy << 1) | ox` (`Bot-W, Bot-E, Top-W, Top-E`).
//! - `West` / `East` (`X` plane): bit `(oy << 1) | oz` (`Bot-N, Bot-S, Top-N, Top-S`).
//!
//! Light crossing from cell `A` to adjacent cell `B` in direction `dir` is
//! blocked iff `(A.face(dir) | B.face(dir.opposite())) == 0b1111`.
//!
//! Done: all slab types (`bottom`, `top`; `double` is full opaque), all 40
//! stair combinations (`half` x `facing` x `shape`), `farmland`, `dirt_path`,
//! and `snow` layers `1..=7` (`layers=8` is full opaque).
//! Not done: piston heads, lecterns, stonecutters, and enchanting tables.
//!
//! Sources: direct chunk-light measurements on the official Java 26.3 server
//! (docs/PROVENANCE.md); minecraft.wiki `Light` and `Opacity`.

/// The 6 cardinal directions of a light step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Dir {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl Dir {
    pub const fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }
}

/// All four quadrants of a face covered.
pub const FULL_FACE: u8 = 0b1111;
/// Bottom two quadrants of a vertical face covered (`oy == 0`).
const BOTTOM_HALF_FACE: u8 = 0b0011;

/// Packed 6-face 4-bit quadrant occlusion mask (`4 bits * 6 faces = 24 bits`).
///
/// `FaceOcclusion::NONE` (`0`) means no directional face occlusion (air,
/// transparent blocks, or full opaque cubes which are already handled by the
/// opaque bitmask).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FaceOcclusion(u32);

impl FaceOcclusion {
    pub const NONE: Self = Self(0);

    /// Packs 6 four-bit face masks `[down, up, north, south, west, east]`.
    pub const fn from_faces(faces: [u8; 6]) -> Self {
        Self(
            (faces[0] as u32 & 0xF)
                | ((faces[1] as u32 & 0xF) << 4)
                | ((faces[2] as u32 & 0xF) << 8)
                | ((faces[3] as u32 & 0xF) << 12)
                | ((faces[4] as u32 & 0xF) << 16)
                | ((faces[5] as u32 & 0xF) << 20),
        )
    }

    /// Projects an 8-bit octant occupancy mask (bit `(oy << 2) | (oz << 1) | ox`)
    /// onto all 6 face quadrant masks in shared world-axis coordinates.
    pub const fn from_octants(octants: u8) -> Self {
        let mut faces = [0u8; 6];
        let mut idx = 0u8;
        while idx < 8 {
            if (octants >> idx) & 1 != 0 {
                let ox = idx & 1;
                let oz = (idx >> 1) & 1;
                let oy = (idx >> 2) & 1;
                if oy == 0 {
                    faces[Dir::Down as usize] |= 1 << ((oz << 1) | ox);
                } else {
                    faces[Dir::Up as usize] |= 1 << ((oz << 1) | ox);
                }
                if oz == 0 {
                    faces[Dir::North as usize] |= 1 << ((oy << 1) | ox);
                } else {
                    faces[Dir::South as usize] |= 1 << ((oy << 1) | ox);
                }
                if ox == 0 {
                    faces[Dir::West as usize] |= 1 << ((oy << 1) | oz);
                } else {
                    faces[Dir::East as usize] |= 1 << ((oy << 1) | oz);
                }
            }
            idx += 1;
        }
        Self::from_faces(faces)
    }

    /// Whether this block has any directional face occlusion.
    #[inline]
    pub const fn is_shaped(self) -> bool {
        self.0 != 0
    }

    /// 4-bit quadrant coverage mask of `dir`.
    #[inline]
    pub const fn face(self, dir: Dir) -> u8 {
        ((self.0 >> (dir as u32 * 4)) & 0xF) as u8
    }

    /// Whether light stepping from `self` into `other` in direction `dir` is
    /// blocked by their combined coverage of the shared face.
    #[inline]
    pub const fn blocks_step(self, other: Self, dir: Dir) -> bool {
        (self.face(dir) | other.face(dir.opposite())) == FULL_FACE
    }

    /// Computes directional light occlusion for a non-opaque block state key.
    pub fn for_block_state(name: &str, key: &str) -> Self {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        if short.ends_with("_slab") {
            return match prop(key, "type") {
                Some("bottom") => Self::from_octants(0x0F),
                Some("top") => Self::from_octants(0xF0),
                _ => Self::NONE,
            };
        }
        if short.ends_with("_stairs") {
            return stair_occlusion(
                prop(key, "half").unwrap_or("bottom"),
                prop(key, "facing").unwrap_or("north"),
                prop(key, "shape").unwrap_or("straight"),
            );
        }
        match short {
            // 15/16-tall blocks cover the full bottom face and lower halves of all sides.
            "farmland" | "dirt_path" => Self::from_faces([
                FULL_FACE,
                0,
                BOTTOM_HALF_FACE,
                BOTTOM_HALF_FACE,
                BOTTOM_HALF_FACE,
                BOTTOM_HALF_FACE,
            ]),
            // Measured on Official 26.3: snow layers 1..=7 only occlude the
            // full bottom face (layers=8 is full opaque in BlockTable).
            "snow" => match prop(key, "layers").and_then(|v| v.parse::<u8>().ok()) {
                Some(1..=7) => Self::from_faces([FULL_FACE, 0, 0, 0, 0, 0]),
                _ => Self::NONE,
            },
            _ => Self::NONE,
        }
    }
}

/// Extracts a single `prop=value` from a block-state key like `minecraft:foo[a=1,b=2]`.
fn prop<'a>(key: &'a str, wanted: &str) -> Option<&'a str> {
    let inner = key.split_once('[')?.1.strip_suffix(']')?;
    for pair in inner.split(',') {
        if let Some((k, v)) = pair.split_once('=')
            && k == wanted
        {
            return Some(v);
        }
    }
    None
}

/// 4-bit horizontal quadrant mask `(oz << 1) | ox` for the half on `facing`.
const fn horizontal_half(facing: &str) -> u8 {
    match facing.as_bytes() {
        b"north" => 0b0011, // oz = 0: NW, NE
        b"south" => 0b1100, // oz = 1: SW, SE
        b"west" => 0b0101,  // ox = 0: NW, SW
        b"east" => 0b1010,  // ox = 1: NE, SE
        _ => 0,
    }
}

/// Counter-clockwise horizontal direction looking from above.
const fn turn_left(facing: &str) -> &'static str {
    match facing.as_bytes() {
        b"north" => "west",
        b"west" => "south",
        b"south" => "east",
        b"east" => "north",
        _ => "north",
    }
}

/// Clockwise horizontal direction looking from above.
const fn turn_right(facing: &str) -> &'static str {
    match facing.as_bytes() {
        b"north" => "east",
        b"east" => "south",
        b"south" => "west",
        b"west" => "north",
        _ => "north",
    }
}

fn stair_occlusion(half: &str, facing: &str, shape: &str) -> FaceOcclusion {
    let back = horizontal_half(facing);
    let step_quads = match shape {
        "straight" => back,
        "inner_left" => back | horizontal_half(turn_left(facing)),
        "inner_right" => back | horizontal_half(turn_right(facing)),
        "outer_left" => back & horizontal_half(turn_left(facing)),
        "outer_right" => back & horizontal_half(turn_right(facing)),
        _ => back,
    };
    let octants = if half == "top" {
        0xF0 | step_quads
    } else {
        0x0F | (step_quads << 4)
    };
    FaceOcclusion::from_octants(octants)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slab_and_stair_faces_match_official_26_3_measurements() {
        let air = FaceOcclusion::NONE;
        let bot = FaceOcclusion::for_block_state(
            "minecraft:stone_slab",
            "minecraft:stone_slab[type=bottom]",
        );
        let top = FaceOcclusion::for_block_state(
            "minecraft:stone_slab",
            "minecraft:stone_slab[type=top]",
        );
        assert!(!air.blocks_step(bot, Dir::Down), "sky enters bottom slab");
        assert!(
            bot.blocks_step(air, Dir::Down),
            "bottom slab blocks downward"
        );
        assert!(
            air.blocks_step(top, Dir::Down),
            "top slab blocks sky from above"
        );
        assert!(
            !bot.blocks_step(air, Dir::West),
            "bottom slab open sideways to air"
        );
        assert!(
            bot.blocks_step(top, Dir::West),
            "bottom slab + top slab seals horizontal face"
        );
        assert!(
            !bot.blocks_step(bot, Dir::West),
            "two bottom slabs stay open horizontally"
        );

        let st_east = FaceOcclusion::for_block_state(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=east,half=bottom,shape=straight]",
        );
        assert!(
            air.blocks_step(st_east, Dir::West),
            "east-facing stair back blocks light from east"
        );
        assert!(
            !st_east.blocks_step(air, Dir::West),
            "west side of east-facing stair is open"
        );

        let st_outer = FaceOcclusion::for_block_state(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=east,half=bottom,shape=outer_left]",
        );
        assert!(
            !air.blocks_step(st_outer, Dir::West),
            "outer_left east stair lets light from east"
        );

        let st_inner = FaceOcclusion::for_block_state(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=east,half=bottom,shape=inner_left]",
        );
        assert!(
            air.blocks_step(st_inner, Dir::West),
            "inner_left east stair blocks light from east"
        );
        assert!(
            air.blocks_step(st_inner, Dir::South),
            "inner_left east stair blocks light from north"
        );

        let st_bn = FaceOcclusion::for_block_state(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]",
        );
        let st_tn = FaceOcclusion::for_block_state(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=north,half=top,shape=straight]",
        );
        assert!(
            st_bn.blocks_step(st_tn, Dir::West),
            "bot+top north stairs seal shared X face"
        );
        assert!(
            st_bn.blocks_step(top, Dir::West),
            "bot north stair + top slab seal shared X face"
        );

        let snow4 = FaceOcclusion::for_block_state("minecraft:snow", "minecraft:snow[layers=4]");
        assert!(
            snow4.blocks_step(air, Dir::Down),
            "snow layer blocks downward"
        );
        assert!(
            !snow4.blocks_step(top, Dir::West),
            "snow layers 1..=7 stay open next to top slab"
        );

        let farm = FaceOcclusion::for_block_state("minecraft:farmland", "minecraft:farmland");
        assert!(farm.blocks_step(air, Dir::Down), "farmland blocks downward");
        assert!(
            !farm.blocks_step(air, Dir::West),
            "farmland lets horizontal light into air"
        );
        assert!(
            farm.blocks_step(top, Dir::West),
            "farmland + top slab seals horizontal face"
        );
    }
}
