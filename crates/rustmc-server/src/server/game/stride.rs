//! One tick of a mob on its legs: walking, stepping up, jumping and falling.
//!
//! Why: animals and monsters are moved by the server, so it has to know where
//! blocks stop them, and they share how.
//!
//! Done: boxes of every shape, among them slabs, stairs, fences and campfires;
//! steps up to 0.6 blocks without a jump and jumps of one block; falls that get
//! faster, chickens that flutter down, floating in fluids, and spiders on walls.
//! TODO: slower steps on soul sand and ice, being pushed by water and by other
//! mobs, and sinking slowly in lava, webs and powder snow.
//!
//! Sources: minecraft.wiki `Entity` (gravity 0.08, drag 0.98) and `Jumping`
//! (0.42); the step height as measured for players
//! (docs/provenance/movement-checks.md).

use super::Game;
use super::movement::room::{Blocks, Room, walls_in};
use super::movement::{STEP, WorldBlocks};
use crate::chunk_adapter::StateKind;

/// Blocks per tick that a falling mob gains, and the share it keeps.
const GRAVITY: f64 = 0.08;
const DRAG: f64 = 0.98;
/// The speed a jump starts with.
const JUMP: f64 = 0.42;
/// The height of a jump over a block, and what a mob must gain by it.
const JUMP_HEIGHT: f64 = 1.0;
/// How much faster a mob rises per tick in a fluid, and how fast at most.
const BUOYANCY: f64 = 0.05;
const RISE: f64 = 0.15;
/// What is left per tick of the speed a blow gave.
const KNOCK_DRAG: f64 = 0.85;
/// How fast a spider goes up a wall.
const CLIMB: f64 = 0.2;
/// A shorter way than this is none.
const NOTHING: f64 = 1.0e-7;

/// What the legs of a mob know of it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Legs {
    pub half_width: f64,
    pub height: f64,
    /// The fastest it falls, if it can slow itself down.
    pub slowest_fall: Option<f64>,
    /// Whether it goes up walls.
    pub climbs: bool,
}

/// Where a mob is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Stance {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub on_ground: bool,
}

/// Moves a mob that wants to go along `way`, or was `knocked` and flies, on by
/// one tick. Returns whether it stands before a wall that it cannot get over.
pub(super) fn stride(
    stance: &mut Stance,
    legs: Legs,
    way: [f64; 2],
    (knocked, in_fluid): (bool, bool),
    blocks: &mut impl Blocks,
) -> bool {
    let [push_x, push_z] = if knocked {
        [stance.velocity[0], stance.velocity[2]].map(|speed| speed * KNOCK_DRAG)
    } else {
        way
    };
    let mut fall = stance.velocity[1];
    if in_fluid {
        fall = (fall + BUOYANCY).min(RISE);
    }

    let start = Room::of_body(stance.position, legs.half_width, legs.height);
    let around = start.swept(0, push_x).swept(2, push_z);
    let walls = walls_in(&around.swept(1, fall), &start, blocks);
    // Up or down first and then along the longer side, as clients do.
    let sides = if push_x.abs() < push_z.abs() {
        [2, 0]
    } else {
        [0, 2]
    };
    let along = |mut room: Room, walls: &[Room]| {
        let mut done = [0.0; 3];
        for axis in sides {
            let by = if axis == 0 { push_x } else { push_z };
            done[axis] = room.reach(axis, by, walls);
            room = room.moved(axis, done[axis]);
        }
        (room, done)
    };
    let gained = |done: [f64; 3]| done[0].abs() + done[2].abs();

    let down = start.reach(1, fall, &walls);
    let landed = fall < 0.0 && down - fall > NOTHING;
    let (_, mut done) = along(start.moved(1, down), &walls);
    done[1] = down;
    let missing = |done| push_x.abs() + push_z.abs() - gained(done) > NOTHING;
    let grounded = stance.on_ground || landed;
    let mut jumps = false;
    if missing(done) && grounded {
        let walls = walls_in(&around.swept(1, JUMP_HEIGHT), &start, blocks);
        let up = start.reach(1, STEP, &walls);
        let (stepped, mut over) = along(start.moved(1, up), &walls);
        // Back down onto what it stepped on.
        over[1] = up + stepped.reach(1, -up, &walls);
        if gained(over) - gained(done) > NOTHING {
            done = over;
        } else if landed {
            let up = start.reach(1, JUMP_HEIGHT, &walls);
            let (_, over) = along(start.moved(1, up), &walls);
            jumps = JUMP_HEIGHT - up < NOTHING && gained(over) - gained(done) > NOTHING;
        }
    }
    let blocked = missing(done);

    for (place, by) in stance.position.iter_mut().zip(done) {
        *place += by;
    }
    stance.velocity[0] = push_x;
    stance.velocity[2] = push_z;
    stance.on_ground = landed && !in_fluid;
    // A floor or a ceiling ends the speed up and down.
    let mut speed = if (done[1] - fall).abs() > NOTHING {
        0.0
    } else {
        fall
    };
    if !in_fluid {
        speed = (speed - GRAVITY) * DRAG;
        if let Some(slowest) = legs.slowest_fall {
            speed = speed.max(slowest);
        }
    }
    if blocked && legs.climbs {
        speed = CLIMB;
        stance.on_ground = false;
    } else if jumps {
        speed = JUMP;
    }
    stance.velocity[1] = speed;
    blocked && !jumps && grounded
}

impl Game {
    /// Moves a mob on by one tick among the blocks of the world.
    pub(super) fn stride_in_world(
        &mut self,
        stance: &mut Stance,
        legs: Legs,
        way: [f64; 2],
        knocked: bool,
    ) -> bool {
        let [x, y, z] = stance.position.map(|place| place.floor() as i32);
        let in_fluid = self
            .store
            .block(x, y, z)
            .and_then(|state| self.source.tables.kind(state))
            == Some(StateKind::Fluid);
        let mut blocks = WorldBlocks {
            store: &self.store,
            tables: &self.source.tables,
            tags: &self.block_tags,
            shapes: &mut self.mob_walls,
        };
        stride(stance, legs, way, (knocked, in_fluid), &mut blocks)
    }
}

#[cfg(test)]
mod tests;
