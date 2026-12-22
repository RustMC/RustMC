//! Whether blocks are in the way of a move.
//!
//! Why: a changed client can walk through walls; the server has to know which
//! moves the blocks allow.
//! Done: the two checks of the official server. A player may not end a move in
//! a block they were not in before, nor beyond one that stops them on the way,
//! for whole blocks, stairs, slabs, fences, walls, panes, doors, trapdoors and
//! gates.
//! TODO: blocks with a shape of their own (chests, pots, candles, beds and so
//! on) are open here until each shape is measured: a box that is too big would
//! hold back players who did nothing wrong. Falling through a floor or a
//! ceiling to a free place is allowed, as on the official server.
//!
//! Sources: moves sent to the official 26.3 server
//! (docs/provenance/movement-checks.md).

use super::super::animals::physics::is_passable_block;
use super::super::explosion::shapes::cuboids;
use super::super::falling::split_state;
use crate::server::placement::double::is_full_block;
use crate::vanilla::feature::BlockTags;

const HALF_WIDTH: f64 = super::super::blocks::PLAYER_WIDTH / 2.0;
/// How far a box may reach into another and still only touch it.
const TOUCH: f64 = 1.0e-6;
/// Height a player walks up without a jump.
const STEP: f64 = 0.6;
/// How far from the place the server expects a move may end, sideways.
const DRIFT: f64 = 0.25;
/// Kinds of blocks whose shape is known exactly, besides whole blocks.
const KNOWN: [&str; 8] = [
    "stairs",
    "slabs",
    "fences",
    "walls",
    "bars",
    "fence_gates",
    "trapdoors",
    "doors",
];

/// A box in the world, from its least corner to its greatest.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Room {
    from: [f64; 3],
    to: [f64; 3],
}

impl Room {
    fn of_player([x, y, z]: [f64; 3], height: f64) -> Self {
        Self {
            from: [x - HALF_WIDTH, y, z - HALF_WIDTH],
            to: [x + HALF_WIDTH, y + height, z + HALF_WIDTH],
        }
    }

    /// Whether both share room on `axis`.
    fn shares(&self, other: &Self, axis: usize) -> bool {
        self.from[axis] < other.to[axis] - TOUCH && self.to[axis] > other.from[axis] + TOUCH
    }

    fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|axis| self.shares(other, axis))
    }

    fn moved(mut self, axis: usize, by: f64) -> Self {
        self.from[axis] += by;
        self.to[axis] += by;
        self
    }

    /// How far this one gets on `axis`, of `by`, before one of `walls`.
    fn reach(&self, axis: usize, by: f64, walls: &[Self]) -> f64 {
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

    /// Moves up or down first and then along the longer side, and gives how far
    /// it got on each axis.
    fn slide(self, by: [f64; 3], walls: &[Self]) -> [f64; 3] {
        let sides = if by[0].abs() < by[2].abs() {
            [1, 2, 0]
        } else {
            [1, 0, 2]
        };
        let mut room = self;
        let mut done = [0.0; 3];
        for axis in sides {
            done[axis] = room.reach(axis, by[axis], walls);
            room = room.moved(axis, done[axis]);
        }
        done
    }
}

/// The boxes of the blocks that reach into the cells between `from` and `to`.
fn walls_between<'a>(
    from: [f64; 3],
    to: [f64; 3],
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> Vec<Room> {
    let cells =
        |axis: usize, below: i32| (from[axis].floor() as i32 - below)..=(to[axis].floor() as i32);
    let mut walls = Vec::new();
    // Fences and walls reach half a block into the cell above them.
    for y in cells(1, 1) {
        for x in cells(0, 0) {
            for z in cells(2, 0) {
                let Some(state) = state_at(x, y, z).filter(|state| !is_passable_block(state))
                else {
                    continue;
                };
                let (base, _) = split_state(state);
                let known = is_full_block(state, tags)
                    || base.ends_with("glass_pane")
                    || KNOWN
                        .iter()
                        .any(|tag| tags.contains(&format!("minecraft:{tag}"), base));
                if known {
                    let corner = [f64::from(x), f64::from(y), f64::from(z)];
                    walls.extend(cuboids(state, tags).iter().map(|cuboid| {
                        let (from, to) = cuboid.corners();
                        Room {
                            from: std::array::from_fn(|axis| corner[axis] + from[axis]),
                            to: std::array::from_fn(|axis| corner[axis] + to[axis]),
                        }
                    }));
                }
            }
        }
    }
    walls
}

/// Whether blocks forbid a player of `height` the move from `from` to `to`.
/// `crosses` players may pass through a wall if there is room behind it, as in
/// Creative.
pub(super) fn is_blocked<'a>(
    from: [f64; 3],
    to: [f64; 3],
    height: f64,
    crosses: bool,
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> bool {
    let (start, end) = (Room::of_player(from, height), Room::of_player(to, height));
    let least = std::array::from_fn(|axis| start.from[axis].min(end.from[axis]));
    let mut greatest: [f64; 3] = std::array::from_fn(|axis| start.to[axis].max(end.to[axis]));
    greatest[1] += STEP;
    let mut walls = walls_between(least, greatest, tags, state_at);
    // Who is in a block already, such as sand that fell on them, may get out.
    walls.retain(|wall| !wall.overlaps(&start));
    if walls.iter().any(|wall| wall.overlaps(&end)) {
        return true;
    }
    if crosses || walls.is_empty() {
        return false;
    }
    let by: [f64; 3] = std::array::from_fn(|axis| to[axis] - from[axis]);
    let missing = |done: [f64; 3]| (by[0] - done[0]).hypot(by[2] - done[2]);
    if missing(start.slide(by, &walls)) <= DRIFT {
        return false;
    }
    let up = start.reach(1, STEP, &walls);
    missing(start.moved(1, up).slide([by[0], 0.0, by[2]], &walls)) > DRIFT
}

/// Whether the player at `position` has any block around, which may hold them.
pub(super) fn is_near_block<'a>(
    position: [f64; 3],
    height: f64,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> bool {
    /// How far around and below the official server looks.
    const AROUND: f64 = 0.0625;
    const BELOW: f64 = 0.55;
    let room = Room::of_player(position, height);
    let cells = |axis: usize, less: f64| {
        ((room.from[axis] - less).floor() as i32)..=((room.to[axis] + AROUND).floor() as i32)
    };
    cells(1, AROUND + BELOW).any(|y| {
        cells(0, AROUND).any(|x| {
            cells(2, AROUND).any(|z| {
                // A place that is not loaded says nothing against the player.
                state_at(x, y, z)
                    .is_none_or(|state| !crate::server::placement::surfaces::is_air(state))
            })
        })
    })
}

#[cfg(test)]
mod tests;
