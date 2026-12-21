//! Falling blocks: sand, red sand, gravel, concrete powder, anvils, and
//! dragon eggs that turn into `minecraft:falling_block` entities, fall with
//! gravity, solidify concrete powder in water, land as blocks or item drops,
//! and preserve state cleanly across server shutdowns.
//!
//! Why: gravity-affected blocks must visibly fall to every viewer, land on the
//! exact tick official Java 26.3 does, harden concrete powder on contact with
//! water, break into items on occupied partial/non-replaceable blocks, and
//! never lose or duplicate blocks when the server stops mid-fall.
//!
//! Measured rules (official Java 26.3, docs/PROVENANCE.md):
//! - Initial scheduled block tick delay: 2 ticks for sand, red sand, gravel,
//!   concrete powder, and anvils; 5 ticks for dragon eggs.
//! - A falling block starts falling when the block directly below it is free
//!   (air, fluid, `#minecraft:fire`, or `#minecraft:replaceable` excluding
//!   8-layer snow).
//! - The entity spawns on the same tick the scheduled block tick fires at
//!   `(x + 0.5, y, z + 0.5)` with `vy = 0.0`, and takes its first physics tick
//!   in that same game tick: `vy -= 0.04`, `y += vy`, collide/land, `vy *= 0.98`.
//!   This reproduces all measured landing ticks for heights 1..=16 (e.g. sand
//!   h=1 -> t=8, h=2 -> t=11, h=4 -> t=16, h=8 -> t=22, h=16 -> t=32;
//!   dragon_egg h=1 -> t=11, h=4 -> t=19).
//! - Landing cell is `floor(land_y)`: full-height blocks (`top = 1.0`, e.g.
//!   stone, top slab, fence) land at `cy + 1`; lower-collision blocks (`top < 1`,
//!   e.g. bottom slab, carpet, snow layers 2..7) land inside `cy`; non-colliding
//!   blocks (`torch`, `poppy`, `rail`, `short_grass`, `snow[layers=1]`) pass
//!   through until hitting solid ground below. If the landing cell is
//!   replaceable (`air`, fluid, fire, `#minecraft:replaceable` except
//!   `snow[layers=2..=8]`), the block places there; otherwise it drops as an
//!   item entity (`gravel` drops gravel, not flint).
//! - Concrete powder converts immediately to its matching `*_concrete` when
//!   placed next to water (four horizontal faces or above), when water arrives
//!   next to it, when entering a water cell mid-fall, or when landing in or
//!   horizontally/top adjacent to water.
//! - On server shutdown, in-flight falling blocks are restored to their
//!   nearest open cell with a scheduled block tick written into chunk NBT so
//!   they resume falling cleanly on restart with zero loss or duplication.
//!
//! Done: full physics, entity spawn/sync/remove packets, concrete powder
//! hardening, partial-block collision and item drops, shutdown restoration,
//! and chunk-unload retention.
//!
//! Not done: anvil fall-damage to mobs/players, probabilistic anvil damage
//! stage progression (`anvil` -> `chipped_anvil` -> `damaged_anvil`), and
//! pointed dripstone.
//!
//! Sources: measured on the official 26.3 server (docs/PROVENANCE.md);
//! minecraft.wiki `Falling Block`, `Concrete Powder`, `Java Edition
//! protocol/Packets` (`Add Entity` data = block state ID, `Entity Position
//! Sync`, `Remove Entities`).

use std::sync::Arc;

use super::Game;
use super::drops::{DRAG, GRAVITY};
use super::fluids::{FluidKind, fluid_state_of_name};
use super::ticks::NORMAL_PRIORITY;
use crate::chunk_adapter::{OVERWORLD_MIN_Y, StateKind};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::protocol::entity_spawn::{EntitySpawnFields, RemoveEntitiesPacket, SpawnEntityPacket};
use crate::server::connection::Outgoing;
use crate::server::world::column::MAX_Y;
use crate::vanilla::feature::BlockTags;

/// Registry name of the falling-block entity type.
pub const FALLING_BLOCK_ENTITY_TYPE: &str = "minecraft:falling_block";

/// Maximum ticks a falling block may remain in flight before dropping/expiring.
const MAX_FALL_TICKS: u32 = 600;

/// Ticks between periodic position-sync broadcasts for a falling block; the
/// client integrates gravity between updates, and we always sync at spawn.
const POSITION_SYNC_INTERVAL: u32 = 4;

/// Directions checked for concrete powder touching water (all except Down, so
/// powder placed over water falls into it and solidifies inside the water).
const WATER_TOUCH_OFFSETS: [(i32, i32, i32); 5] =
    [(-1, 0, 0), (1, 0, 0), (0, 0, -1), (0, 0, 1), (0, 1, 0)];

/// One in-flight falling block entity.
#[derive(Debug, Clone)]
pub struct FallingBlock {
    pub entity_id: i32,
    uuid: [u8; 16],
    /// Block state ID carried by this entity (`Add Entity` `data` field).
    pub block_state: u32,
    /// Origin block column `(x, z)` (falling blocks move purely vertically).
    pub origin_x: i32,
    pub origin_z: i32,
    /// Current bottom-Y coordinate in world space.
    pub y: f64,
    /// Vertical velocity in blocks per tick.
    pub vy: f64,
    /// Number of physics ticks elapsed since spawn.
    pub age: u32,
}

impl FallingBlock {
    /// World coordinates of the entity (`x + 0.5, y, z + 0.5`).
    pub fn position(&self) -> [f64; 3] {
        [
            f64::from(self.origin_x) + 0.5,
            self.y,
            f64::from(self.origin_z) + 0.5,
        ]
    }

    /// Chunk `(cx, cz)` currently holding this falling block.
    pub fn chunk(&self) -> (i32, i32) {
        (self.origin_x.div_euclid(16), self.origin_z.div_euclid(16))
    }
}

fn split_state(key: &str) -> (&str, &str) {
    match key.split_once('[') {
        Some((base, rest)) => (base, rest.trim_end_matches(']')),
        None => (key, ""),
    }
}

fn property<'a>(props: &'a str, name: &str) -> Option<&'a str> {
    props.split(',').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == name).then_some(v)
    })
}

/// Returns the hardened concrete block name if `base` is a `*_concrete_powder`.
pub fn solidified_concrete_name(base: &str) -> Option<String> {
    let prefix = base.strip_suffix("_concrete_powder")?;
    Some(format!("{prefix}_concrete"))
}

/// Whether a falling block at `y` can start falling into `below_key` at `y - 1`.
///
/// Measured on official 26.3: air, fluids, `#minecraft:fire`, and
/// `#minecraft:replaceable` (excluding 8-layer snow) allow falling; torches,
/// flowers, buttons, rails, signs, carpets, bottom slabs, and cobwebs hold it.
pub fn can_fall_through(below_key: &str, tags: &BlockTags) -> bool {
    let (base, props) = split_state(below_key);
    if matches!(
        base,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
    ) {
        return true;
    }
    if base == "minecraft:snow" {
        return property(props, "layers") != Some("8");
    }
    if !tags.is_empty() {
        tags.contains("minecraft:fire", base) || tags.contains("minecraft:replaceable", base)
    } else {
        matches!(
            base,
            "minecraft:fire"
                | "minecraft:soul_fire"
                | "minecraft:short_grass"
                | "minecraft:tall_grass"
                | "minecraft:fern"
                | "minecraft:large_fern"
                | "minecraft:vine"
                | "minecraft:dead_bush"
        )
    }
}

/// Whether a falling block landing in cell `key` replaces `key` with its block
/// rather than breaking into a dropped item.
///
/// Measured on official 26.3: air, fluids, fire, and `#minecraft:replaceable`
/// except `snow[layers=2..=8]` are replaced; torches, flowers, buttons, rails,
/// signs, carpets, bottom slabs, and snow layers 2..8 break the falling block.
pub fn can_replace_on_land(key: &str, tags: &BlockTags) -> bool {
    let (base, props) = split_state(key);
    if base == "minecraft:snow" {
        return property(props, "layers") == Some("1");
    }
    can_fall_through(key, tags)
}

/// Top collision surface height in `(0.0, 1.0]` within cell `key`, or `None`
/// when a falling block passes straight through `key`.
pub fn collision_top(key: &str, kind: Option<StateKind>, tags: &BlockTags) -> Option<f64> {
    let (base, props) = split_state(key);
    if matches!(
        base,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:fire"
            | "minecraft:soul_fire"
            | "minecraft:cobweb"
    ) {
        return None;
    }
    if base == "minecraft:snow" {
        let layers: u8 = property(props, "layers")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        return if layers <= 1 {
            None
        } else if layers >= 8 {
            Some(1.0)
        } else {
            Some(f64::from(layers - 1) / 8.0)
        };
    }
    if base.ends_with("_slab") {
        return match property(props, "type") {
            Some("bottom") => Some(0.5),
            _ => Some(1.0),
        };
    }
    if base.ends_with("_carpet")
        || (!tags.is_empty() && tags.contains("minecraft:wool_carpets", base))
    {
        return Some(1.0 / 16.0);
    }
    if base.ends_with("_trapdoor") && property(props, "open") != Some("true") {
        return match property(props, "half") {
            Some("bottom") => Some(3.0 / 16.0),
            _ => Some(1.0),
        };
    }
    if matches!(
        base,
        "minecraft:chest" | "minecraft:trapped_chest" | "minecraft:ender_chest"
    ) || base.ends_with("_copper_chest")
    {
        return Some(14.0 / 16.0);
    }
    if matches!(base, "minecraft:farmland" | "minecraft:dirt_path") {
        return Some(15.0 / 16.0);
    }
    if matches!(base, "minecraft:soul_sand" | "minecraft:mud") {
        return Some(14.0 / 16.0);
    }
    if base == "minecraft:enchanting_table" {
        return Some(12.0 / 16.0);
    }
    if base == "minecraft:daylight_detector" {
        return Some(6.0 / 16.0);
    }
    if base == "minecraft:stonecutter" || base == "minecraft:cake" {
        return Some(9.0 / 16.0);
    }
    if base == "minecraft:repeater" || base == "minecraft:comparator" {
        return Some(2.0 / 16.0);
    }
    if base == "minecraft:lily_pad" {
        return Some(1.5 / 16.0);
    }
    if base.ends_with("_bed") {
        return Some(9.0 / 16.0);
    }

    // Non-colliding decorations (torches, flowers, grass, buttons, rails, signs,
    // banners, pressure plates, levers, crops, saplings, etc.) let sand pass.
    let name = base.strip_prefix("minecraft:").unwrap_or(base);
    if (!tags.is_empty()
        && (tags.contains("minecraft:replaceable", base)
            || tags.contains("minecraft:rails", base)
            || tags.contains("minecraft:buttons", base)
            || tags.contains("minecraft:pressure_plates", base)
            || tags.contains("minecraft:all_signs", base)
            || tags.contains("minecraft:banners", base)
            || tags.contains("minecraft:small_flowers", base)
            || tags.contains("minecraft:saplings", base)
            || tags.contains("minecraft:crops", base)))
        || matches!(
            name,
            "torch"
                | "wall_torch"
                | "soul_torch"
                | "soul_wall_torch"
                | "redstone_torch"
                | "redstone_wall_torch"
                | "copper_torch"
                | "copper_wall_torch"
                | "lever"
                | "redstone_wire"
                | "tripwire"
                | "tripwire_hook"
                | "ladder"
                | "sugar_cane"
                | "poppy"
                | "dandelion"
                | "short_grass"
                | "tall_grass"
                | "oak_button"
                | "rail"
                | "oak_sign"
                | "oak_wall_sign"
                | "pink_petals"
                | "wildflowers"
                | "leaf_litter"
        )
    {
        return None;
    }

    if !tags.is_empty() && !tags.contains("minecraft:blocks_motion", base) {
        return None;
    }
    if matches!(kind, Some(StateKind::Air | StateKind::Fluid)) {
        return None;
    }
    Some(1.0)
}

/// Whether `pos` contains water (source, flowing, or waterlogged block).
fn has_water_at(game: &Game, pos: (i32, i32, i32)) -> bool {
    game.store
        .block(pos.0, pos.1, pos.2)
        .and_then(|id| game.source.tables.state_name(id))
        .and_then(fluid_state_of_name)
        .is_some_and(|f| f.kind == FluidKind::Water)
}

/// Whether any horizontal neighbour or the block directly above `pos` holds water.
fn touches_water(game: &Game, pos: (i32, i32, i32)) -> bool {
    WATER_TOUCH_OFFSETS
        .iter()
        .any(|&(dx, dy, dz)| has_water_at(game, (pos.0 + dx, pos.1 + dy, pos.2 + dz)))
}

fn spawn_falling_packet(entity: &FallingBlock, entity_type: i32) -> Option<Packet> {
    let packet = SpawnEntityPacket::new(EntitySpawnFields {
        entity_id: entity.entity_id,
        uuid: entity.uuid,
        entity_type,
        position: entity.position(),
        pitch: 0,
        yaw: 0,
        head_yaw: 0,
        data: entity.block_state as i32,
    })
    .ok()?
    .with_velocity([0.0, entity.vy, 0.0]);
    let mut body = Vec::new();
    packet.encode_payload(&mut body);
    Some(Packet {
        id: clientbound::ADD_ENTITY,
        body,
    })
}

fn position_sync_packet(entity: &FallingBlock) -> Packet {
    let mut body = Vec::new();
    put_varint(entity.entity_id as u32, &mut body);
    put_varint(0, &mut body);
    for axis in entity.position() {
        body.extend(axis.to_be_bytes());
    }
    body.extend(0f32.to_be_bytes());
    body.extend(0f32.to_be_bytes());
    body.push(0); // airborne
    Packet {
        id: clientbound::ENTITY_POSITION_SYNC,
        body,
    }
}

fn remove_entity_packet(entity_id: i32) -> Packet {
    let mut body = Vec::new();
    RemoveEntitiesPacket::single(entity_id).encode_payload(&mut body);
    Packet {
        id: clientbound::REMOVE_ENTITIES,
        body,
    }
}

impl Game {
    /// Checks whether a `*_concrete_powder` block at `pos` is touching water
    /// horizontally or from above, turning it immediately into `*_concrete`.
    pub(super) fn react_concrete_powder_with_water(&mut self, pos: (i32, i32, i32)) -> bool {
        let Some(state_id) = self.store.block(pos.0, pos.1, pos.2) else {
            return false;
        };
        let Some(name) = self.source.tables.state_name(state_id) else {
            return false;
        };
        let (base, _) = split_state(name);
        let Some(concrete_name) = solidified_concrete_name(base) else {
            return false;
        };
        if !touches_water(self, pos) {
            return false;
        }
        let Ok(concrete) = self.source.tables.state(&concrete_name) else {
            return false;
        };
        self.set_block(pos, concrete.id)
    }

    /// Executes a scheduled falling-block tick at `pos`.
    pub(super) fn tick_falling_block(&mut self, pos: (i32, i32, i32), scheduled_target: &str) {
        if pos.1 <= OVERWORLD_MIN_Y {
            return;
        }
        let Some(state_id) = self.store.block(pos.0, pos.1, pos.2) else {
            return;
        };
        let Some(name) = self.source.tables.state_name(state_id).map(str::to_owned) else {
            return;
        };
        let (base, _) = split_state(&name);
        if base != scheduled_target {
            return;
        }
        // Concrete powder touching water hardens in place instead of falling.
        if self.react_concrete_powder_with_water(pos) {
            return;
        }
        let below = (pos.0, pos.1 - 1, pos.2);
        let Some(below_id) = self.store.block(below.0, below.1, below.2) else {
            return;
        };
        let Some(below_name) = self.source.tables.state_name(below_id) else {
            return;
        };
        if !can_fall_through(below_name, &self.block_tags) {
            return;
        }
        let air = self.source.tables.air_state();
        if !self.set_block(pos, air) {
            return;
        }
        self.spawn_falling_block(pos, state_id);
    }

    /// Spawns a `falling_block` entity at `pos` carrying `block_state`.
    fn spawn_falling_block(&mut self, (x, y, z): (i32, i32, i32), block_state: u32) {
        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let mut uuid = [0u8; 16];
        let _ = random_bytes(&mut uuid);
        uuid[6] = (uuid[6] & 0x0f) | 0x40;
        uuid[8] = (uuid[8] & 0x3f) | 0x80;

        let entity = FallingBlock {
            entity_id,
            uuid,
            block_state,
            origin_x: x,
            origin_z: z,
            y: f64::from(y),
            vy: 0.0,
            age: 0,
        };
        self.falling.insert(entity_id, entity);
        self.broadcast_falling_spawn(entity_id);
    }

    fn broadcast_falling_spawn(&mut self, entity_id: i32) {
        let Some(entity_type) = self
            .falling_block_entity_type
            .and_then(|t| i32::try_from(t).ok())
        else {
            return;
        };
        let Some(entity) = self.falling.get(&entity_id) else {
            return;
        };
        let chunk = entity.chunk();
        let Some(packet) = spawn_falling_packet(entity, entity_type) else {
            return;
        };
        let shared = Arc::new(packet);
        for viewer in self.players.values_mut() {
            if viewer.view.has_sent(chunk) && viewer.seen.insert(entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&shared)));
            }
        }
    }

    fn remove_falling_entity(&mut self, entity_id: i32) {
        if self.falling.remove(&entity_id).is_none() {
            return;
        }
        let removed = Arc::new(remove_entity_packet(entity_id));
        for viewer in self.players.values_mut() {
            if viewer.seen.remove(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&removed)));
            }
        }
    }

    /// Advances every in-flight falling block by one game tick (in deterministic
    /// spawn order so stacked columns settle cleanly from bottom to top).
    pub(super) fn tick_falling(&mut self) {
        let ids: Vec<i32> = self.falling.keys().copied().collect();
        for id in ids {
            self.step_falling_entity(id);
        }
        self.track_falling();
    }

    fn step_falling_entity(&mut self, entity_id: i32) {
        let Some(mut entity) = self.falling.get(&entity_id).cloned() else {
            return;
        };
        let chunk = entity.chunk();
        if !self.store.is_loaded(chunk) {
            return;
        }

        let old_y = entity.y;
        entity.vy -= GRAVITY;
        let mut new_y = old_y + entity.vy;
        entity.age = entity.age.saturating_add(1);

        // Fell out of the bottom of the world: remove cleanly.
        if new_y < f64::from(OVERWORLD_MIN_Y - 64) {
            self.remove_falling_entity(entity_id);
            return;
        }

        let powder_concrete = self
            .source
            .tables
            .state_name(entity.block_state)
            .and_then(|k| solidified_concrete_name(split_state(k).0));

        // Sweep downward through integer cells crossed during this tick to find
        // the highest collision surface at or below `old_y` and at or above `new_y`.
        let top_cell = old_y.floor() as i32;
        let bot_cell = (new_y.floor() as i32).max(OVERWORLD_MIN_Y);
        let mut landed_y: Option<f64> = None;
        for cy in (bot_cell..=top_cell).rev() {
            if !(OVERWORLD_MIN_Y..=MAX_Y).contains(&cy) {
                continue;
            }
            let Some(cell_id) = self.store.block(entity.origin_x, cy, entity.origin_z) else {
                continue;
            };
            let Some(cell_name) = self.source.tables.state_name(cell_id) else {
                continue;
            };
            let cell_kind = self.source.tables.kind(cell_id);
            if let Some(top_offset) = collision_top(cell_name, cell_kind, &self.block_tags) {
                let surface_y = f64::from(cy) + top_offset;
                if old_y + 1e-6 >= surface_y && new_y <= surface_y {
                    landed_y = Some(surface_y);
                    new_y = surface_y;
                    break;
                }
            }
        }

        if let Some(surface_y) = landed_y {
            let land_pos = (entity.origin_x, surface_y.floor() as i32, entity.origin_z);
            self.finish_falling_landing(entity_id, &entity, land_pos, powder_concrete.as_deref());
            return;
        }

        // Concrete powder hardens mid-fall only if it actually enters a water block
        // (not merely passing horizontally adjacent to water before landing).
        if let Some(ref concrete_name) = powder_concrete {
            let cur_y = new_y.floor() as i32;
            let cur_pos = (entity.origin_x, cur_y, entity.origin_z);
            let replaceable = self
                .store
                .block(cur_pos.0, cur_pos.1, cur_pos.2)
                .and_then(|id| self.source.tables.state_name(id))
                .is_some_and(|name| can_replace_on_land(name, &self.block_tags));
            if (OVERWORLD_MIN_Y..=MAX_Y).contains(&cur_y)
                && replaceable
                && has_water_at(self, cur_pos)
                && let Ok(concrete) = self.source.tables.state(concrete_name)
            {
                let _ = self.set_block(cur_pos, concrete.id);
                self.remove_falling_entity(entity_id);
                return;
            }
        }

        if entity.age >= MAX_FALL_TICKS {
            let drop_pos = (
                entity.origin_x,
                (new_y.floor() as i32).clamp(OVERWORLD_MIN_Y, MAX_Y),
                entity.origin_z,
            );
            self.drop_falling_item(drop_pos, entity.block_state);
            self.remove_falling_entity(entity_id);
            return;
        }

        entity.y = new_y;
        entity.vy *= DRAG;
        let sync = entity.age.is_multiple_of(POSITION_SYNC_INTERVAL);
        self.falling.insert(entity_id, entity);
        if sync && let Some(ent) = self.falling.get(&entity_id) {
            let packet = Arc::new(position_sync_packet(ent));
            for viewer in self.players.values() {
                if viewer.seen.contains(&entity_id) {
                    viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
                }
            }
        }
    }

    fn finish_falling_landing(
        &mut self,
        entity_id: i32,
        entity: &FallingBlock,
        land_pos: (i32, i32, i32),
        powder_concrete: Option<&str>,
    ) {
        let target_replaceable = self
            .store
            .block(land_pos.0, land_pos.1, land_pos.2)
            .and_then(|id| self.source.tables.state_name(id))
            .is_some_and(|name| can_replace_on_land(name, &self.block_tags));

        if target_replaceable {
            let final_state = if let Some(concrete_name) = powder_concrete
                && (has_water_at(self, land_pos) || touches_water(self, land_pos))
                && let Ok(concrete) = self.source.tables.state(concrete_name)
            {
                concrete.id
            } else {
                entity.block_state
            };
            let _ = self.set_block(land_pos, final_state);
        } else {
            self.drop_falling_item(land_pos, entity.block_state);
        }
        self.remove_falling_entity(entity_id);
    }

    /// Spawns the block's own item drop when a falling block breaks on an
    /// occupied non-replaceable cell (`gravel` drops gravel, not flint).
    fn drop_falling_item(&mut self, pos: (i32, i32, i32), block_state: u32) {
        let Some(name) = self.source.tables.state_name(block_state) else {
            return;
        };
        let base = split_state(name).0;
        // Fragile suspicious blocks vanish without dropping an item.
        if matches!(
            base,
            "minecraft:suspicious_sand" | "minecraft:suspicious_gravel"
        ) {
            return;
        }
        let max = self.items.max_stack(base).unwrap_or(64);
        if let Ok(stack) = ItemStack::try_new(base, 1, max) {
            self.spawn_item(stack, pos);
        }
    }

    /// Synchronises newly entering / leaving viewers with active falling blocks.
    fn track_falling(&mut self) {
        let Some(entity_type) = self
            .falling_block_entity_type
            .and_then(|t| i32::try_from(t).ok())
        else {
            return;
        };
        for entity in self.falling.values() {
            let chunk = entity.chunk();
            let spawn = spawn_falling_packet(entity, entity_type);
            for viewer in self.players.values_mut() {
                let visible = viewer.view.has_sent(chunk);
                let known = viewer.seen.contains(&entity.entity_id);
                if visible && !known {
                    if let Some(pkt) = &spawn {
                        viewer.handle.send(Outgoing::Packet(pkt.clone()));
                        viewer.seen.insert(entity.entity_id);
                    }
                } else if !visible && known {
                    viewer.seen.remove(&entity.entity_id);
                    viewer
                        .handle
                        .send(Outgoing::Packet(remove_entity_packet(entity.entity_id)));
                }
            }
        }
    }

    /// Restores every in-flight falling block back into the nearest open block
    /// cell before shutdown save, scheduling its falling tick into chunk NBT
    /// so nothing is lost or duplicated across a server restart.
    pub(super) fn persist_falling_on_shutdown(&mut self) {
        let entries: Vec<FallingBlock> = self.falling.values().cloned().collect();
        self.falling.clear();
        for entity in entries {
            let start_y = (entity.y.floor() as i32).clamp(OVERWORLD_MIN_Y, MAX_Y);
            let mut placed = false;
            for y in start_y..=MAX_Y {
                let pos = (entity.origin_x, y, entity.origin_z);
                let replaceable = self
                    .store
                    .block(pos.0, pos.1, pos.2)
                    .and_then(|id| self.source.tables.state_name(id))
                    .is_some_and(|name| can_replace_on_land(name, &self.block_tags));
                if replaceable {
                    // `set_block` schedules the block's falling tick via `on_block_changed`,
                    // which `sync_chunk_ticks_for_save` persists to chunk NBT `block_ticks`.
                    if self.set_block(pos, entity.block_state) {
                        placed = true;
                        break;
                    }
                }
            }
            if !placed {
                // If the whole column was somehow full, keep a fallback block tick
                // at start_y without losing the block.
                let pos = (entity.origin_x, start_y, entity.origin_z);
                let target = self
                    .source
                    .tables
                    .state_name(entity.block_state)
                    .map_or_else(
                        || "minecraft:sand".to_owned(),
                        |k| split_state(k).0.to_owned(),
                    );
                let _ = self.schedule_block_tick(pos, target, 1, NORMAL_PRIORITY);
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
