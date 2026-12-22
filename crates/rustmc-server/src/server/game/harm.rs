//! What the world itself does to a player: lava, fire, water, walls, hot or
//! sharp blocks, the cold of powder snow (`freeze`) and the end of a fall
//! (`landing`).
//!
//! Why: survival has to be dangerous, and the server owns health, air and the
//! burning timer, so a client cannot ignore any of them.
//!
//! Measured tick by tick on the official Java 26.3 server
//! (docs/provenance/harmful-blocks.md):
//! - A box 0.6 wide that overlaps lava or fire is in it. Lava deals 4 and
//!   sets the burning timer to 300 ticks; fire and soul fire deal 1 and 2.
//! - In fire the timer climbs from -20 by one per tick; at 0 it becomes 160.
//! - A burning player takes 1 damage whenever the timer is a multiple of 20.
//!   Water puts the fire out at once.
//! - With the eyes under water, air drops by one per tick from 300; at -20 it
//!   goes back to 0 and 2 damage are dealt. Out of water it gains 4 per tick.
//! - A box 0.48 wide at eye height inside a full block suffocates.
//! - A player who no longer fits standing crouches, or else crawls, from the
//!   next tick, with the eyes lower: a block dropped on the head hurts once.
//!   One who cannot even crawl stays as they are.
//! - Within 10 ticks of a hit only a larger one counts, and only by the
//!   difference.
//!
//! Done: everything above, and campfires, magma blocks and cactus, for players.
//! TODO: showing the forced crouch and crawl to other players; the same dangers
//! for animals, monsters (issue 287) and dropped items; sweet berry bushes and
//! wither roses; rain putting out fire; Fire Resistance, Water Breathing, Respiration and fire protection; the game
//! rules that switch kinds of damage off; wear on armor that takes a hit.
//!
//! Sources: measurements on the official Java 26.3 server; the damage type and
//! tag files of its data report; minecraft.wiki `Damage` (sneaking on magma).

use std::sync::Arc;

mod freeze;
mod landing;

pub use freeze::WalkingSpeed;

use super::Game;
use super::combat::{damage_after_armor, worn_armor_stats};
use super::explosion::shapes::cuboids;
use super::falling::split_state;
use super::fluids::{FluidKind, fluid_state_of_name};
use super::health::{Cause, Health, takes_damage};
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::placement::is_full_block;
use crate::storage::players::{FULL_AIR, MIN_AIR, NOT_BURNING};
use crate::vanilla::feature::BlockTags;

/// Air regained per tick out of water.
const AIR_GAIN: i32 = 4;
/// Burning time lava gives, in ticks.
const LAVA_BURN_TICKS: i32 = 300;
/// Burning time fire gives once its timer reaches 0.
const FIRE_BURN_TICKS: i32 = 160;
/// Ticks between two hits of a burning player.
const BURN_INTERVAL: i32 = 20;
const BURN_DAMAGE: f32 = 1.0;
const DROWN_DAMAGE: f32 = 2.0;
const LAVA_DAMAGE: f32 = 4.0;
const FIRE_DAMAGE: f32 = 1.0;
const SOUL_FIRE_DAMAGE: f32 = 2.0;
/// Campfires, magma blocks, cactus and walls.
const BLOCK_DAMAGE: f32 = 1.0;
const SOUL_CAMPFIRE_DAMAGE: f32 = 2.0;

const HALF_WIDTH: f64 = 0.3;
const STANDING_HEIGHT: f64 = 1.8;
const CROUCHING_HEIGHT: f64 = 1.5;
/// Height of a crawling or swimming player, and of their eyes.
const CRAWLING_HEIGHT: f64 = 0.6;
const CRAWLING_EYE: f64 = 0.4;
/// Half the width of the box at eye height that walls are checked with.
const EYE_HALF_WIDTH: f64 = 0.24;
/// How far the feet may be from a block's top and still stand on it.
const ON_TOP: f64 = 0.003;
/// Keeps a box that only touches a cell's side out of that cell.
const TOUCH: f64 = 1.0e-5;
/// Parts in the height of a full source or falling fluid.
const FLUID_PARTS: f64 = 9.0;

/// Blocks that are lower than a cell and still suffocate, with their height.
const LOW_SUFFOCATING: [(&str, f64); 4] = [
    ("soul_sand", 0.875),
    ("mud", 0.875),
    ("farmland", 0.9375),
    ("dirt_path", 0.9375),
];
/// Full blocks, besides leaves, glass and copper grates, that do not suffocate.
const OPEN_FULL_BLOCKS: [&str; 2] = ["chorus_flower", "mangrove_roots"];
/// How far below the feet the block lies that a player walks on.
const GROUND_DEPTH: f64 = 0.2;
/// World Event: a block breaks, with its particles and sound.
const EVENT_BLOCK_BREAKS: i32 = 2001;
/// Water plants, which always hold water.
const WATER_PLANTS: [&str; 4] = ["kelp", "kelp_plant", "seagrass", "tall_seagrass"];

/// A way the world hurts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hazard {
    Fall,
    /// A fall onto the tip of a dripstone.
    Stalagmite,
    Void,
    Starve,
    Drown,
    Lava,
    Fire,
    Burning,
    Wall,
    HotFloor,
    Campfire,
    Cactus,
    Freeze,
}

impl Hazard {
    /// The damage type the client is told.
    pub fn damage_type(self) -> &'static str {
        match self {
            Self::Fall => "minecraft:fall",
            Self::Stalagmite => "minecraft:stalagmite",
            Self::Void => "minecraft:out_of_world",
            Self::Starve => "minecraft:starve",
            Self::Drown => "minecraft:drown",
            Self::Lava => "minecraft:lava",
            Self::Fire => "minecraft:in_fire",
            Self::Burning => "minecraft:on_fire",
            Self::Wall => "minecraft:in_wall",
            Self::HotFloor => "minecraft:hot_floor",
            Self::Campfire => "minecraft:campfire",
            Self::Cactus => "minecraft:cactus",
            Self::Freeze => "minecraft:freeze",
        }
    }

    /// The `exhaustion` of the damage type's file.
    pub fn exhaustion(self) -> f32 {
        match self {
            Self::Lava | Self::Fire | Self::HotFloor | Self::Campfire | Self::Cactus => 0.1,
            _ => 0.0,
        }
    }

    /// Whether armor helps (the `bypasses_armor` damage type tag).
    pub fn armor_helps(self) -> bool {
        matches!(
            self,
            Self::Lava | Self::Fire | Self::HotFloor | Self::Campfire | Self::Cactus
        )
    }

    /// Vanilla's English death message.
    pub fn message(self, name: &str) -> String {
        match self {
            Self::Fall => format!("{name} fell from a high place"),
            Self::Stalagmite => format!("{name} was impaled on a stalagmite"),
            Self::Void => format!("{name} fell out of the world"),
            Self::Starve => format!("{name} starved to death"),
            Self::Drown => format!("{name} drowned"),
            Self::Lava => format!("{name} tried to swim in lava"),
            Self::Fire | Self::Campfire => format!("{name} went up in flames"),
            Self::Burning => format!("{name} burned to death"),
            Self::Wall => format!("{name} suffocated in a wall"),
            Self::HotFloor => format!("{name} discovered the floor was lava"),
            Self::Cactus => format!("{name} was pricked to death"),
            Self::Freeze => format!("{name} froze to death"),
        }
    }
}

/// How much room a player takes up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Body {
    #[default]
    Standing,
    Crouching,
    Crawling,
}

impl Body {
    pub(super) fn height(self) -> f64 {
        match self {
            Self::Standing => STANDING_HEIGHT,
            Self::Crouching => CROUCHING_HEIGHT,
            Self::Crawling => CRAWLING_HEIGHT,
        }
    }

    fn eye(self, feet: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Standing => super::reach::eye_position(feet, false),
            Self::Crouching => super::reach::eye_position(feet, true),
            Self::Crawling => [feet[0], feet[1] + CRAWLING_EYE, feet[2]],
        }
    }
}

/// What a player's body is touching.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Surroundings {
    pub eyes_in_water: bool,
    pub in_water: bool,
    pub in_lava: bool,
    /// Damage of the hottest fire touched.
    pub fire: Option<f32>,
    pub campfire: Option<f32>,
    pub cactus: bool,
    pub magma: bool,
    pub in_wall: bool,
    /// The column of the nearest powder snow touched.
    pub powder_snow: Option<(i32, i32)>,
    /// Whether there is a block, of any kind, right below the feet.
    pub over_block: bool,
}

/// The hits of one tick, and whether water or snow put a fire out.
#[derive(Debug, Default, PartialEq)]
pub struct Harmed {
    pub hits: Vec<(f32, Hazard)>,
    pub extinguished: bool,
    /// The powder snow the player touches is gone.
    pub melted: bool,
}

impl Health {
    /// Moves air and the burning timer on by one tick. `flicker` is the random
    /// 1 or 2 ticks that a fire adds to a player who already burns.
    pub fn tick_harm(&mut self, at: &Surroundings, flicker: i32) -> Harmed {
        let mut harmed = Harmed::default();
        if at.powder_snow.is_some() && self.fire > 0 {
            harmed.melted = true;
            harmed.extinguished = true;
            self.fire = NOT_BURNING;
        }
        if at.in_water {
            harmed.extinguished |= self.fire > 0;
            self.fire = NOT_BURNING;
        }
        if self.fire > 0 {
            if self.fire % BURN_INTERVAL == 0 && !at.in_lava {
                harmed.hits.push((BURN_DAMAGE, Hazard::Burning));
            }
            self.fire -= 1;
        }
        if at.in_wall {
            harmed.hits.push((BLOCK_DAMAGE, Hazard::Wall));
        }
        if at.eyes_in_water {
            self.air -= 1;
            if self.air <= MIN_AIR {
                self.air = 0;
                harmed.hits.push((DROWN_DAMAGE, Hazard::Drown));
            }
        } else {
            self.air = (self.air + AIR_GAIN).min(FULL_AIR);
        }
        if at.cactus {
            harmed.hits.push((BLOCK_DAMAGE, Hazard::Cactus));
        }
        if let Some(damage) = at.campfire {
            harmed.hits.push((damage, Hazard::Campfire));
        }
        if at.magma {
            harmed.hits.push((BLOCK_DAMAGE, Hazard::HotFloor));
        }
        if let Some(damage) = at.fire {
            self.fire += if self.fire < 0 { 1 } else { flicker };
            if self.fire >= 0 {
                self.fire = self.fire.max(FIRE_BURN_TICKS);
            }
            harmed.hits.push((damage, Hazard::Fire));
        }
        if at.in_lava {
            self.fire = self.fire.max(LAVA_BURN_TICKS);
            harmed.hits.push((LAVA_DAMAGE, Hazard::Lava));
        }
        if at.fire.is_none() && !at.in_lava && self.fire <= 0 {
            self.fire = NOT_BURNING;
        }
        harmed
    }

    /// Puts air and the burning timer back to rest, as for a player who takes
    /// no damage.
    pub fn rest(&mut self) {
        self.air = FULL_AIR;
        self.fire = NOT_BURNING;
    }
}

/// The part of a hit of `amount` that counts while `protected` ticks remain
/// from a hit of `last`.
fn counted(amount: f32, protected: u32, last: f32) -> Option<f32> {
    let above = if protected == 0 {
        amount
    } else {
        amount - last
    };
    (above > 0.0).then_some(above)
}

fn short(state: &str) -> &str {
    let (base, _) = split_state(state);
    base.strip_prefix("minecraft:").unwrap_or(base)
}

/// How far up its cell the block `state` suffocates; `None` when it does not.
fn suffocating_height(state: &str, tags: &BlockTags) -> Option<f64> {
    let (base, _) = split_state(state);
    let name = short(state);
    if let Some((_, height)) = LOW_SUFFOCATING.iter().find(|(low, _)| *low == name) {
        return Some(*height);
    }
    let open = tags.contains("minecraft:leaves", base)
        || (tags.contains("minecraft:impermeable", base) && name != "barrier")
        || name.ends_with("copper_grate")
        || OPEN_FULL_BLOCKS.contains(&name);
    (!open && tags.contains("minecraft:causes_suffocation", base) && is_full_block(state, tags))
        .then_some(1.0)
}

/// The kind of fluid in a cell and how far up the cell it stands.
pub(super) fn fluid_in(state: &str) -> Option<(FluidKind, f64)> {
    if WATER_PLANTS.contains(&short(state)) {
        return Some((FluidKind::Water, 8.0 / FLUID_PARTS));
    }
    // A bubble column is water that lets its swimmer breathe.
    let fluid = fluid_state_of_name(state)?;
    Some((fluid.kind, f64::from(fluid.amount) / FLUID_PARTS))
}

fn is_air(state: &str) -> bool {
    matches!(short(state), "air" | "cave_air" | "void_air")
}

/// The square of the distance from a place to the middle of a column.
fn away_squared((x, z): (f64, f64), (cx, cz): (i32, i32)) -> f64 {
    (f64::from(cx) + 0.5 - x).powi(2) + (f64::from(cz) + 0.5 - z).powi(2)
}

/// The cells that the range `from..to` overlaps.
fn cells(from: f64, to: f64) -> std::ops::RangeInclusive<i32> {
    ((from + TOUCH).floor() as i32)..=((to - TOUCH).floor() as i32)
}

/// What a player standing at `position` touches; `state_at` names the block of
/// a cell, `None` where no chunk is loaded.
pub(super) fn surroundings<'a>(
    position: [f64; 3],
    body: Body,
    sneaking: bool,
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> Surroundings {
    let [x, y, z] = position;
    let mut at = Surroundings::default();
    let height = body.height();
    let mut snow_away = f64::INFINITY;
    let ground = (y - GROUND_DEPTH).floor() as i32;
    for cx in cells(x - HALF_WIDTH, x + HALF_WIDTH) {
        for cz in cells(z - HALF_WIDTH, z + HALF_WIDTH) {
            at.over_block |= state_at(cx, ground, cz).is_some_and(|state| !is_air(state));
            for cy in cells(y, y + height) {
                let Some(state) = state_at(cx, cy, cz) else {
                    continue;
                };
                let (base, properties) = split_state(state);
                let lit = !properties.split(',').any(|pair| pair == "lit=false");
                match short(state) {
                    "fire" => at.fire = at.fire.or(Some(FIRE_DAMAGE)),
                    "soul_fire" => at.fire = Some(SOUL_FIRE_DAMAGE),
                    "cactus" => at.cactus = true,
                    "powder_snow" => {
                        let away = away_squared((x, z), (cx, cz));
                        if away < snow_away {
                            snow_away = away;
                            at.powder_snow = Some((cx, cz));
                        }
                    }
                    "soul_campfire" if lit => at.campfire = Some(SOUL_CAMPFIRE_DAMAGE),
                    _ if lit && tags.contains("minecraft:campfires", base) => {
                        at.campfire = at.campfire.or(Some(BLOCK_DAMAGE));
                    }
                    _ => {}
                }
                if let Some((kind, level)) = fluid_in(state) {
                    // The same fluid above fills the cell to the top.
                    let above = state_at(cx, cy + 1, cz).and_then(fluid_in);
                    let level = if above.is_some_and(|(other, _)| other == kind) {
                        1.0
                    } else {
                        level
                    };
                    if y < f64::from(cy) + level {
                        match kind {
                            FluidKind::Water => at.in_water = true,
                            FluidKind::Lava => at.in_lava = true,
                        }
                    }
                }
            }
        }
    }

    let eye = body.eye(position);
    let eye_cell = |v: f64| v.floor() as i32;
    if let Some(state) = state_at(eye_cell(x), eye_cell(eye[1]), eye_cell(z))
        && let Some((FluidKind::Water, level)) = fluid_in(state)
    {
        let above = state_at(eye_cell(x), eye_cell(eye[1]) + 1, eye_cell(z)).and_then(fluid_in);
        let level = if matches!(above, Some((FluidKind::Water, _))) {
            1.0
        } else {
            level
        };
        at.eyes_in_water = eye[1] < f64::from(eye_cell(eye[1])) + level;
    }
    for cx in cells(x - EYE_HALF_WIDTH, x + EYE_HALF_WIDTH) {
        for cz in cells(z - EYE_HALF_WIDTH, z + EYE_HALF_WIDTH) {
            let cy = eye_cell(eye[1]);
            at.in_wall |= state_at(cx, cy, cz)
                .and_then(|state| suffocating_height(state, tags))
                .is_some_and(|height| eye[1] < f64::from(cy) + height);
        }
    }

    // Magma burns the one who stands on it: of the blocks under the feet, the
    // nearest to the middle of the player.
    if !sneaking && (y - y.round()).abs() < ON_TOP {
        let cy = y.round() as i32 - 1;
        let mut nearest: Option<(f64, &str)> = None;
        for cx in cells(x - HALF_WIDTH, x + HALF_WIDTH) {
            for cz in cells(z - HALF_WIDTH, z + HALF_WIDTH) {
                let Some(state) = state_at(cx, cy, cz)
                    .filter(|state| !super::animals::physics::is_passable_block(state))
                else {
                    continue;
                };
                let away = away_squared((x, z), (cx, cz));
                if nearest.is_none_or(|(best, _)| away < best) {
                    nearest = Some((away, state));
                }
            }
        }
        at.magma = nearest.is_some_and(|(_, state)| short(state) == "magma_block");
    }
    at
}

/// The room a player at `position` can take: what they ask for by sneaking or
/// not, or the next smaller one when a block is in the way. `None` when even
/// crawling is in the way: the player then stays as they are.
pub(super) fn body_that_fits<'a>(
    position: [f64; 3],
    sneaking: bool,
    tags: &BlockTags,
    state_at: impl Fn(i32, i32, i32) -> Option<&'a str>,
) -> Option<Body> {
    let [x, y, z] = position;
    let fits = |body: Body| {
        let from = [x - HALF_WIDTH + TOUCH, y + TOUCH, z - HALF_WIDTH + TOUCH];
        let to = [
            x + HALF_WIDTH - TOUCH,
            y + body.height() - TOUCH,
            z + HALF_WIDTH - TOUCH,
        ];
        cells(from[0], to[0]).all(|cx| {
            cells(from[2], to[2]).all(|cz| {
                cells(from[1], to[1]).all(|cy| {
                    let Some(state) = state_at(cx, cy, cz)
                        .filter(|state| !super::animals::physics::is_passable_block(state))
                    else {
                        return true;
                    };
                    let corner = [f64::from(cx), f64::from(cy), f64::from(cz)];
                    let from = std::array::from_fn(|axis| from[axis] - corner[axis]);
                    let to = std::array::from_fn(|axis| to[axis] - corner[axis]);
                    !cuboids(state, tags)
                        .iter()
                        .any(|cuboid| cuboid.overlaps(from, to))
                })
            })
        })
    };
    if !fits(Body::Crawling) {
        None
    } else if !sneaking && fits(Body::Standing) {
        Some(Body::Standing)
    } else if fits(Body::Crouching) {
        Some(Body::Crouching)
    } else {
        Some(Body::Crawling)
    }
}

impl Game {
    /// Moves every player's air, burning timer and frost on and hurts them for
    /// what they touch.
    pub(super) fn tick_harm(&mut self) {
        let ids: Vec<ConnectionId> = self.players.keys().copied().collect();
        for id in ids {
            let Some(player) = self.players.get(&id) else {
                continue;
            };
            if player.health.dead {
                continue;
            }
            let (position, body, sneaking) = (player.position, player.health.body, player.sneaking);
            let state_at = |x, y, z| {
                let state = self.store.block(x, y, z)?;
                self.source.tables.state_name(state)
            };
            let at = surroundings(position, body, sneaking, &self.block_tags, state_at);
            // Like the official server, the body gives way one tick later.
            let vulnerable = takes_damage(player.game_mode);
            let next_body = vulnerable
                .then(|| body_that_fits(position, sneaking, &self.block_tags, state_at))
                .flatten();
            let tick = self.tick;
            let flicker = 1 + self.random.next_int_bounded(2) as i32;
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            if at.in_lava {
                player.health.slow_fall(position[1]);
            }
            let mut harmed = Harmed::default();
            if vulnerable {
                player.health.body = next_body.unwrap_or(body);
                harmed = player.health.tick_harm(&at, flicker);
            } else {
                player.health.rest();
            }
            if player.game_mode != GameMode::Spectator {
                let cold = player.health.tick_freezing(&at, &player.inventory, tick);
                harmed.hits.extend(cold.filter(|_| vulnerable));
            }
            let speed = WalkingSpeed::of(player, at.over_block);
            if speed != player.walking_speed {
                player.walking_speed = speed;
                if let Some(packet) = speed.packet(player.entity_id, &self.ids) {
                    player.handle.send(Outgoing::Packet(packet));
                }
            }
            if harmed.melted
                && let Some(column) = at.powder_snow
            {
                self.melt_snow(position, body, column);
            }
            if harmed.extinguished {
                let pitch = 1.6 + (self.random.next_float() - self.random.next_float()) * 0.4;
                self.play_combat_sound(
                    position,
                    "minecraft:entity.generic.extinguish_fire",
                    0.7,
                    pitch,
                );
            }
            for (amount, hazard) in harmed.hits {
                if self.hurt_by_world(id, amount, hazard) && hazard == Hazard::Lava {
                    let pitch = 2.0 + self.random.next_float() * 0.4;
                    self.play_combat_sound(position, "minecraft:entity.generic.burn", 0.4, pitch);
                }
            }
        }
    }

    /// Breaks the powder snow in `column` that a burning player touches.
    fn melt_snow(&mut self, position: [f64; 3], body: Body, (x, z): (i32, i32)) {
        for y in cells(position[1], position[1] + body.height()) {
            let Some(state) = self.store.block(x, y, z) else {
                continue;
            };
            let name = self.source.tables.state_name(state);
            if name.map(short) == Some("powder_snow")
                && self.set_block((x, y, z), self.source.tables.air_state())
            {
                self.broadcast_level_event(EVENT_BLOCK_BREAKS, (x, y, z), state as i32, false);
                self.after_break((x, y, z), state, None, None);
            }
        }
    }

    /// Hurts a player with something that is not a creature; `false` when the
    /// player was still protected by an earlier hit.
    pub(super) fn hurt_by_world(&mut self, id: ConnectionId, amount: f32, hazard: Hazard) -> bool {
        let Some(player) = self.players.get_mut(&id) else {
            return false;
        };
        if player.health.dead || amount <= 0.0 {
            return false;
        }
        let fresh = player.hurt_ticks == 0;
        let Some(above) = counted(amount, player.hurt_ticks, player.last_hurt) else {
            return false;
        };
        player.last_hurt = amount;
        let mut dealt = above;
        if hazard.armor_helps() {
            let (defense, toughness) = worn_armor_stats(&player.inventory);
            dealt = damage_after_armor(above, defense, toughness);
        }
        player.health.add_exhaustion(hazard.exhaustion());
        let entity_id = player.entity_id;
        if fresh {
            player.hurt_ticks = super::combat::PLAYER_HURT_IMMUNITY_TICKS;
            self.broadcast_world_damage(id, entity_id, hazard);
        }
        self.damage(id, dealt, Cause::World(hazard));
        true
    }

    /// `Damage Event` without an attacker, to the player and those who see it.
    fn broadcast_world_damage(&self, id: ConnectionId, entity_id: i32, hazard: Hazard) {
        let mut body = Vec::new();
        put_varint(entity_id as u32, &mut body);
        let kind = self.dynamic_ids.damage_type_id(hazard.damage_type());
        put_varint(kind.unwrap_or(0), &mut body);
        // No causing entity, no direct entity, no source position.
        body.extend([0, 0, 0]);
        let packet = Arc::new(Packet {
            id: clientbound::DAMAGE_EVENT,
            body,
        });
        for (&viewer_id, viewer) in &self.players {
            if viewer_id == id || viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }
}

#[cfg(test)]
mod tests;
