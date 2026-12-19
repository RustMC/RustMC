//! Block face directions shared by world events and features.
//!
//! The block interaction rules themselves (reach, digging, placement) live in
//! the server's game module; reach is measured as on the official server in
//! `server/game/reach.rs`.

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
