//! The six directions a block face can point in.
//!
//! Why: icicles, dripstone and other generated features grow towards or away
//! from a neighbouring block, and need its position.

/// 3D cardinal and vertical directions for block faces and neighbor offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Direction {
    pub const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];

    /// Returns the coordinate offset along this direction: (x, y, z).
    #[inline]
    pub fn offset(self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        match self {
            Self::Down => (x, y.saturating_sub(1), z),
            Self::Up => (x, y.saturating_add(1), z),
            Self::North => (x, y, z.saturating_sub(1)),
            Self::South => (x, y, z.saturating_add(1)),
            Self::West => (x.saturating_sub(1), y, z),
            Self::East => (x.saturating_add(1), y, z),
        }
    }

    /// Returns the unit vector (dx, dy, dz) for this direction.
    #[inline]
    pub const fn unit_vector(self) -> (i32, i32, i32) {
        match self {
            Self::Down => (0, -1, 0),
            Self::Up => (0, 1, 0),
            Self::North => (0, 0, -1),
            Self::South => (0, 0, 1),
            Self::West => (-1, 0, 0),
            Self::East => (1, 0, 0),
        }
    }

    /// Returns the opposite direction.
    #[inline]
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

#[cfg(test)]
mod tests {
    use super::Direction;

    #[test]
    fn offsets_and_opposites_follow_the_axes() {
        assert_eq!(Direction::Down.offset(10, 20, 30), (10, 19, 30));
        assert_eq!(Direction::Up.offset(10, 20, 30), (10, 21, 30));
        assert_eq!(Direction::North.offset(10, 20, 30), (10, 20, 29));
        assert_eq!(Direction::South.offset(10, 20, 30), (10, 20, 31));
        assert_eq!(Direction::West.offset(10, 20, 30), (9, 20, 30));
        assert_eq!(Direction::East.offset(10, 20, 30), (11, 20, 30));
        for direction in Direction::ALL {
            let (x, y, z) = direction.unit_vector();
            assert_eq!(direction.offset(0, 0, 0), (x, y, z));
            assert_eq!(direction.opposite().unit_vector(), (-x, -y, -z));
        }
    }
}
