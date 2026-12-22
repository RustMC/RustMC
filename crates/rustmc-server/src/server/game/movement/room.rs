//! Boxes in the world, and how far one gets among others.
//!
//! Why: players, animals and monsters are stopped by the same blocks.
//! Done: moving a box along one direction until another is in the way.
//! Sources: the size of the gap that still counts as a touch comes from the moves
//! in docs/provenance/movement-checks.md.

use super::super::explosion::shapes::Cuboid;

/// How far a box may reach into another and still only touch it.
const TOUCH: f64 = 1.0e-6;

/// A box in the world, from its least corner to its greatest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::server::game) struct Room {
    pub from: [f64; 3],
    pub to: [f64; 3],
}

impl Room {
    /// The room of a body with its feet at a place.
    pub fn of_body([x, y, z]: [f64; 3], half_width: f64, height: f64) -> Self {
        Self {
            from: [x - half_width, y, z - half_width],
            to: [x + half_width, y + height, z + half_width],
        }
    }

    /// Whether both share room on `axis`.
    fn shares(&self, other: &Self, axis: usize) -> bool {
        self.from[axis] < other.to[axis] - TOUCH && self.to[axis] > other.from[axis] + TOUCH
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|axis| self.shares(other, axis))
    }

    pub fn moved(mut self, axis: usize, by: f64) -> Self {
        self.from[axis] += by;
        self.to[axis] += by;
        self
    }

    /// How far this one gets on `axis`, of `by`, before one of `walls`.
    pub fn reach(&self, axis: usize, by: f64, walls: &[Self]) -> f64 {
        let beside = |wall: &&Self| {
            (0..3)
                .filter(|other| *other != axis)
                .all(|a| self.shares(wall, a))
        };
        walls.iter().filter(beside).fold(by, |by, wall| {
            let ahead = wall.from[axis] - self.to[axis];
            let behind = wall.to[axis] - self.from[axis];
            if by > 0.0 && ahead >= -TOUCH {
                by.min(ahead.max(0.0))
            } else if by < 0.0 && behind <= TOUCH {
                by.max(behind.min(0.0))
            } else {
                by
            }
        })
    }

    /// The room this one passes on its way of `by` along `axis`.
    pub fn swept(mut self, axis: usize, by: f64) -> Self {
        if by < 0.0 {
            self.from[axis] += by;
        } else {
            self.to[axis] += by;
        }
        self
    }
}

/// Gives each box of the block in a cell to a function.
pub(in crate::server::game) trait Blocks {
    fn each_box(&mut self, cell: [i32; 3], take: &mut dyn FnMut(&Cuboid));
}

/// The boxes that reach into `room`. Who is in a block already at `start`, such as
/// sand that fell on them, may get out, so those do not count.
pub(in crate::server::game) fn walls_in(
    room: &Room,
    start: &Room,
    blocks: &mut impl Blocks,
) -> Vec<Room> {
    let mut walls = Vec::new();
    let cells = |axis: usize| (room.from[axis].floor() as i32)..=(room.to[axis].floor() as i32);
    // Fences and walls reach half a block into the cell above them.
    for y in (*cells(1).start() - 1)..=*cells(1).end() {
        for x in cells(0) {
            for z in cells(2) {
                let corner = [x, y, z].map(f64::from);
                blocks.each_box([x, y, z], &mut |cuboid| {
                    let (from, to) = cuboid.corners();
                    let wall = Room {
                        from: std::array::from_fn(|axis| corner[axis] + from[axis]),
                        to: std::array::from_fn(|axis| corner[axis] + to[axis]),
                    };
                    if !wall.overlaps(start) {
                        walls.push(wall);
                    }
                });
            }
        }
    }
    walls
}
