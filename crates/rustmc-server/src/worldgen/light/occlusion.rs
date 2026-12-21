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
//! and `snow` layers `1..=7` (bottom face, and sides from half height;
//! `layers=8` absorbs all light).
//! TODO: piston heads, lecterns, stonecutters and enchanting tables; measure
//! daylight detectors and end portal frames on the official server.
//!
//! Sources: direct chunk-light measurements on the official Java 26.3 server
//! (docs/PROVENANCE.md); minecraft.wiki `Light` and `Opacity`.

use crate::vanilla::feature::BlockTags;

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
/// The four octants of a block's lower half (`oy == 0`).
const LOWER_OCTANTS: u8 = 0x0F;
/// The four octants of a block's upper half (`oy == 1`).
const UPPER_OCTANTS: u8 = 0xF0;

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

    /// Computes directional light occlusion for a block state that does not
    /// absorb all light. Slabs and stairs are found by the official
    /// `minecraft:slabs` and `minecraft:stairs` block tags; a missing or
    /// unknown shape property is an error, so a changed data pack fails at load
    /// instead of silently letting light through.
    ///
    /// `highest` gives the highest value of a numeric property of this block
    /// (snow's `layers`), from the block report.
    pub fn for_block_state(
        name: &str,
        key: &str,
        tags: &BlockTags,
        highest: impl Fn(&str) -> Option<u8>,
    ) -> Result<Self, String> {
        let need = |wanted: &str| {
            prop(key, wanted).ok_or_else(|| format!("{key}: no `{wanted}` property"))
        };
        let unknown = |wanted: &str, value: &str| format!("{key}: unknown {wanted} `{value}`");
        if tags.contains(SLABS_TAG, name) {
            return match need("type")? {
                "bottom" => Ok(Self::from_octants(LOWER_OCTANTS)),
                "top" => Ok(Self::from_octants(UPPER_OCTANTS)),
                // A double slab is a full cube; it absorbs all light instead.
                "double" => Ok(Self::NONE),
                other => Err(unknown("type", other)),
            };
        }
        if tags.contains(STAIRS_TAG, name) {
            let half = need("half")?;
            let facing = need("facing")?;
            let shape = need("shape")?;
            let top = match half {
                "top" => true,
                "bottom" => false,
                other => return Err(unknown("half", other)),
            };
            return stair_occlusion(top, facing, shape).ok_or_else(|| {
                format!("{key}: unknown stair facing `{facing}` or shape `{shape}`")
            });
        }
        match name {
            // Measured on official 26.3: these 15/16-tall blocks cover the full
            // bottom face and the lower halves of all sides.
            "minecraft:farmland" | "minecraft:dirt_path" => Ok(Self::from_faces([
                FULL_FACE,
                0,
                BOTTOM_HALF_FACE,
                BOTTOM_HALF_FACE,
                BOTTOM_HALF_FACE,
                BOTTOM_HALF_FACE,
            ])),
            // Measured on official 26.3: snow below its full height covers the
            // bottom face, and its sides up to its height. On the 2x2 grid a
            // side counts as half covered from half the highest layer count
            // (layers 4 to 7 beside a top slab seal, 1 to 3 do not). Full snow
            // absorbs all light and never gets here.
            "minecraft:snow" => {
                let text = need("layers")?;
                let layers = text.parse::<u8>().map_err(|_| unknown("layers", text))?;
                let full = highest("layers").ok_or_else(|| format!("{key}: no layer count"))?;
                let side = if u16::from(layers) * 2 >= u16::from(full) {
                    BOTTOM_HALF_FACE
                } else {
                    0
                };
                Ok(Self::from_faces([FULL_FACE, 0, side, side, side, side]))
            }
            _ => Ok(Self::NONE),
        }
    }
}

/// Official block tag of every slab.
const SLABS_TAG: &str = "minecraft:slabs";
/// Official block tag of every stair.
const STAIRS_TAG: &str = "minecraft:stairs";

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
fn horizontal_half(facing: &str) -> Option<u8> {
    match facing {
        "north" => Some(0b0011), // oz = 0: NW, NE
        "south" => Some(0b1100), // oz = 1: SW, SE
        "west" => Some(0b0101),  // ox = 0: NW, SW
        "east" => Some(0b1010),  // ox = 1: NE, SE
        _ => None,
    }
}

/// Counter-clockwise horizontal direction looking from above.
fn turn_left(facing: &str) -> Option<&'static str> {
    match facing {
        "north" => Some("west"),
        "west" => Some("south"),
        "south" => Some("east"),
        "east" => Some("north"),
        _ => None,
    }
}

/// Clockwise horizontal direction looking from above.
fn turn_right(facing: &str) -> Option<&'static str> {
    match facing {
        "north" => Some("east"),
        "east" => Some("south"),
        "south" => Some("west"),
        "west" => Some("north"),
        _ => None,
    }
}

/// The faces of a stair; `None` for an unknown facing or shape.
fn stair_occlusion(top: bool, facing: &str, shape: &str) -> Option<FaceOcclusion> {
    let back = horizontal_half(facing)?;
    let step_quads = match shape {
        "straight" => back,
        "inner_left" => back | horizontal_half(turn_left(facing)?)?,
        "inner_right" => back | horizontal_half(turn_right(facing)?)?,
        "outer_left" => back & horizontal_half(turn_left(facing)?)?,
        "outer_right" => back & horizontal_half(turn_right(facing)?)?,
        _ => return None,
    };
    let octants = if top {
        UPPER_OCTANTS | step_quads
    } else {
        LOWER_OCTANTS | (step_quads << 4)
    };
    Some(FaceOcclusion::from_octants(octants))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags() -> BlockTags {
        BlockTags::from_pairs(&[
            (SLABS_TAG, &["minecraft:stone_slab"]),
            (STAIRS_TAG, &["minecraft:oak_stairs"]),
        ])
    }

    fn shape(name: &str, key: &str) -> FaceOcclusion {
        FaceOcclusion::for_block_state(name, key, &tags(), |_| Some(8)).expect("known shape")
    }

    #[test]
    fn missing_or_unknown_shape_properties_are_errors() {
        let tags = tags();
        for (name, key) in [
            ("minecraft:stone_slab", "minecraft:stone_slab"),
            (
                "minecraft:stone_slab",
                "minecraft:stone_slab[type=sideways]",
            ),
            (
                "minecraft:oak_stairs",
                "minecraft:oak_stairs[half=bottom,shape=straight]",
            ),
            (
                "minecraft:oak_stairs",
                "minecraft:oak_stairs[facing=up,half=bottom,shape=straight]",
            ),
            (
                "minecraft:oak_stairs",
                "minecraft:oak_stairs[facing=east,half=middle,shape=straight]",
            ),
            (
                "minecraft:oak_stairs",
                "minecraft:oak_stairs[facing=east,half=bottom,shape=curved]",
            ),
            ("minecraft:snow", "minecraft:snow"),
            ("minecraft:snow", "minecraft:snow[layers=deep]"),
        ] {
            assert!(
                FaceOcclusion::for_block_state(name, key, &tags, |_| Some(8)).is_err(),
                "{key} must be rejected"
            );
        }
    }

    #[test]
    fn slabs_and_stairs_come_from_the_tags_not_the_name() {
        let none = BlockTags::default();
        let untagged = FaceOcclusion::for_block_state(
            "minecraft:stone_slab",
            "minecraft:stone_slab[type=bottom]",
            &none,
            |_| None,
        );
        assert_eq!(untagged, Ok(FaceOcclusion::NONE));
        let tags = BlockTags::from_pairs(&[(SLABS_TAG, &["minecraft:odd_block"])]);
        let tagged = FaceOcclusion::for_block_state(
            "minecraft:odd_block",
            "minecraft:odd_block[type=top]",
            &tags,
            |_| None,
        );
        assert_eq!(tagged, Ok(FaceOcclusion::from_octants(UPPER_OCTANTS)));
    }

    #[test]
    fn slab_and_stair_faces_match_official_26_3_measurements() {
        let air = FaceOcclusion::NONE;
        let bot = shape("minecraft:stone_slab", "minecraft:stone_slab[type=bottom]");
        let top = shape("minecraft:stone_slab", "minecraft:stone_slab[type=top]");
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

        let st_east = shape(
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

        let st_outer = shape(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=east,half=bottom,shape=outer_left]",
        );
        assert!(
            !air.blocks_step(st_outer, Dir::West),
            "outer_left east stair lets light from east"
        );

        let st_inner = shape(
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

        let st_bn = shape(
            "minecraft:oak_stairs",
            "minecraft:oak_stairs[facing=north,half=bottom,shape=straight]",
        );
        let st_tn = shape(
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

        // Measured on official 26.3: every snow layer blocks downward; beside a
        // top slab layers 4 to 7 seal the shared side and 1 to 3 do not; two
        // snow layers never seal each other sideways.
        for layers in 1..=7 {
            let snow = shape(
                "minecraft:snow",
                &format!("minecraft:snow[layers={layers}]"),
            );
            assert!(
                snow.blocks_step(air, Dir::Down),
                "snow {layers} blocks downward"
            );
            assert_eq!(
                snow.blocks_step(top, Dir::West),
                layers >= 4,
                "snow {layers} beside a top slab"
            );
            assert!(
                !snow.blocks_step(snow, Dir::West),
                "snow {layers} beside snow"
            );
        }

        let farm = shape("minecraft:farmland", "minecraft:farmland");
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
