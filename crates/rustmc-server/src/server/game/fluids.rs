//! Water and lava flow, waterlogged blocks, fluid mixing, washed-away blocks,
//! and bucket use.
//!
//! Why: fluids are a core part of Minecraft's world rules; every flow level,
//! timing delay, drop-off preference, mixing outcome and bucket action must
//! match the official 26.3 server without loading unloaded chunks or stalling
//! the tick.
//!
//! Measured flow rules:
//! - Overworld water ticks every 5 game ticks with horizontal drop-off 1 and
//!   searches up to 5 horizontal steps from a cell for a drop-off (1 step to
//!   the neighbour plus up to 4 further steps). Overworld lava ticks every 30
//!   game ticks with horizontal drop-off 2 and searches up to 3 horizontal
//!   steps (1 + 2).
//! - A non-source cell updates from its open orthogonal neighbours: if two or
//!   more adjacent same-kind sources sit beside it over a solid or same-source
//!   block and source conversion is enabled, it becomes a source; else if the
//!   same fluid can enter from directly above, it becomes falling (level 8);
//!   else it takes the highest open horizontal neighbour amount minus drop-off,
//!   or drains to air if that reaches 0.
//! - When spreading sideways, each open horizontal neighbour is scored by one
//!   breadth-first search for the fewest passable horizontal steps to a cell
//!   whose bottom is open to drop into air, a washable block, or the same
//!   fluid. If any neighbour can reach a drop-off within the search horizon,
//!   fluid spreads only into the neighbour(s) tied for the shortest distance;
//!   otherwise it spreads into all open horizontal neighbours.
//!
//! Done: Overworld water and lava flow, draining, source conversion,
//! waterlogged block face occlusion and spreading, tag-driven blocking and
//! washing away with water loot drops, water+lava mixing into obsidian,
//! cobblestone and stone with the fizz world event (1501), and Survival /
//! Creative bucket fill, empty, waterlog and drain via Use Item.
//!
//! Not done: Nether lava rules (delay 10, drop-off 1), sponges, bubble
//! columns, swimming/drowning/lava damage, snow melting, and `/gamerule`
//! command wiring (the rules live on `Game` and default to 26.3 values).
//!
//! Sources: official 26.3 block tags `minecraft:blocks_fluid_flow`,
//! `minecraft:washed_away_by_fluids`, `minecraft:blocks_motion` and
//! `minecraft:air`; minecraft.wiki `Water`, `Lava`, `Waterlogging`, `Bucket`,
//! `Java Edition protocol/Packets` (World Event 1501); and direct measurements
//! on the official 26.3 server (docs/PROVENANCE.md).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::Arc;

mod buckets;

use super::Game;
use super::ticks::{LAVA_OVERWORLD_TICK_DELAY, NORMAL_PRIORITY, WATER_TICK_DELAY};
use crate::chunk_adapter::StateKind;
use crate::java_packets::play::clientbound;
use crate::java_wire::pack_block_position;
use crate::net::framing::Packet;
use crate::server::connection::Outgoing;
use crate::server::world::view::chunk_of;
use crate::vanilla::feature::BlockTags;

/// World Event id for lava extinguishing into obsidian, cobblestone or stone
/// (plays the fizz sound and spawns smoke particles on the client).
pub const LEVEL_EVENT_LAVA_FIZZ: i32 = 1501;

/// Horizontal drop-off in fluid amount per block for water and Overworld lava.
const WATER_DROP_OFF: u8 = 1;
const LAVA_OVERWORLD_DROP_OFF: u8 = 2;
/// Maximum additional horizontal steps from a neighbour cell when searching
/// for a drop-off (1 step to the neighbour + radius = 5 for water, 3 for lava).
const WATER_DROP_SEARCH_RADIUS: u8 = 4;
const LAVA_OVERWORLD_DROP_SEARCH_RADIUS: u8 = 2;
/// Full fluid amount (source or falling).
const MAX_FLUID_AMOUNT: u8 = 8;
/// Compass horizontal directions in the measured 26.3 spread order
/// (north, south, west, east).
const COMPASS: [Dir; 4] = [Dir::North, Dir::South, Dir::West, Dir::East];
/// Directions checked for immediate lava-meets-water mixing (all but Down).
const MIX_DIRS: [Dir; 5] = [Dir::North, Dir::East, Dir::South, Dir::West, Dir::Up];

/// Game rules controlling whether two adjacent fluid sources create a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FluidRules {
    /// `minecraft:water_source_conversion` (default `true` on 26.3).
    pub water_source_conversion: bool,
    /// `minecraft:lava_source_conversion` (default `false` on 26.3).
    pub lava_source_conversion: bool,
}

impl Default for FluidRules {
    fn default() -> Self {
        Self {
            water_source_conversion: true,
            lava_source_conversion: false,
        }
    }
}

/// The two fluid families.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluidKind {
    Water,
    Lava,
}

impl FluidKind {
    pub fn tick_delay(self) -> u64 {
        match self {
            Self::Water => WATER_TICK_DELAY,
            Self::Lava => LAVA_OVERWORLD_TICK_DELAY,
        }
    }

    fn drop_off(self) -> u8 {
        match self {
            Self::Water => WATER_DROP_OFF,
            Self::Lava => LAVA_OVERWORLD_DROP_OFF,
        }
    }

    fn drop_search_radius(self) -> u8 {
        match self {
            Self::Water => WATER_DROP_SEARCH_RADIUS,
            Self::Lava => LAVA_OVERWORLD_DROP_SEARCH_RADIUS,
        }
    }

    fn can_convert_to_source(self, rules: FluidRules) -> bool {
        match self {
            Self::Water => rules.water_source_conversion,
            Self::Lava => rules.lava_source_conversion,
        }
    }

    fn target_name(self, source: bool) -> &'static str {
        match (self, source) {
            (Self::Water, true) => "minecraft:water",
            (Self::Water, false) => "minecraft:flowing_water",
            (Self::Lava, true) => "minecraft:lava",
            (Self::Lava, false) => "minecraft:flowing_lava",
        }
    }

    fn block_name(self) -> &'static str {
        match self {
            Self::Water => "minecraft:water",
            Self::Lava => "minecraft:lava",
        }
    }
}

/// Parsed fluid state of one block cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FluidState {
    pub kind: FluidKind,
    /// 8 for source or falling; 1..=7 for horizontal flowing (`8 - level`).
    pub amount: u8,
    pub falling: bool,
    pub source: bool,
}

impl FluidState {
    pub fn source(kind: FluidKind) -> Self {
        Self {
            kind,
            amount: MAX_FLUID_AMOUNT,
            falling: false,
            source: true,
        }
    }

    pub fn falling(kind: FluidKind) -> Self {
        Self {
            kind,
            amount: MAX_FLUID_AMOUNT,
            falling: true,
            source: false,
        }
    }

    pub fn flowing(kind: FluidKind, amount: u8) -> Self {
        Self {
            kind,
            amount: amount.clamp(1, MAX_FLUID_AMOUNT),
            falling: false,
            source: false,
        }
    }

    /// Block state `level` property (0 source, 1..=7 flowing, 8 falling).
    pub fn legacy_level(self) -> u8 {
        if self.source {
            0
        } else if self.falling {
            8
        } else {
            MAX_FLUID_AMOUNT.saturating_sub(self.amount).clamp(1, 7)
        }
    }

    pub fn state_key(self) -> String {
        format!("{}[level={}]", self.kind.block_name(), self.legacy_level())
    }
}

/// Six orthogonal directions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Dir {
    fn offset(self) -> (i32, i32, i32) {
        match self {
            Self::Down => (0, -1, 0),
            Self::Up => (0, 1, 0),
            Self::North => (0, 0, -1),
            Self::South => (0, 0, 1),
            Self::West => (-1, 0, 0),
            Self::East => (1, 0, 0),
        }
    }

    fn step(self, (x, y, z): (i32, i32, i32)) -> (i32, i32, i32) {
        let (dx, dy, dz) = self.offset();
        (x + dx, y + dy, z + dz)
    }

    fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::North => Self::South,
            Self::South => Self::North,
            Self::West => Self::East,
            Self::East => Self::West,
        }
    }

    fn cw(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
            other => other,
        }
    }

    fn ccw(self) -> Self {
        match self {
            Self::North => Self::West,
            Self::West => Self::South,
            Self::South => Self::East,
            Self::East => Self::North,
            other => other,
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "west" => Some(Self::West),
            "east" => Some(Self::East),
            _ => None,
        }
    }
}

/// Splits `minecraft:name[a=b,c=d]` into the base name and property slice.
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

/// Returns the fluid state represented by a block-state key, if any.
pub fn fluid_state_of_name(key: &str) -> Option<FluidState> {
    let (base, props) = split_state(key);
    let kind = match base {
        "minecraft:water" => FluidKind::Water,
        "minecraft:lava" => FluidKind::Lava,
        _ => {
            return (property(props, "waterlogged") == Some("true"))
                .then(|| FluidState::source(FluidKind::Water));
        }
    };
    let level: u8 = property(props, "level")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if level == 0 {
        Some(FluidState::source(kind))
    } else if level < 8 {
        Some(FluidState::flowing(kind, MAX_FLUID_AMOUNT - level))
    } else {
        let amount = if level == 8 {
            MAX_FLUID_AMOUNT
        } else {
            MAX_FLUID_AMOUNT.saturating_sub(level - 8).max(1)
        };
        Some(FluidState {
            kind,
            amount,
            falling: true,
            source: false,
        })
    }
}

/// Rewrites `waterlogged=false` <-> `waterlogged=true` in a block-state key.
fn with_waterlogged(key: &str, value: bool) -> Option<String> {
    let (base, props) = split_state(key);
    if props.is_empty() {
        return None;
    }
    let mut map: BTreeMap<&str, &str> = BTreeMap::new();
    let mut found = false;
    for pair in props.split(',') {
        let (k, v) = pair.split_once('=')?;
        if k == "waterlogged" {
            found = true;
            map.insert(k, if value { "true" } else { "false" });
        } else {
            map.insert(k, v);
        }
    }
    if !found {
        return None;
    }
    let joined = map
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",");
    Some(format!("{base}[{joined}]"))
}

/// Whether `key` is an air block.
fn is_air_name(key: &str, tags: &BlockTags) -> bool {
    let (base, _) = split_state(key);
    if !tags.is_empty() {
        tags.contains("minecraft:air", base)
    } else {
        matches!(
            base,
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    }
}

/// Whether `key` is a block that fluids can enter/wash away (air, fluid, or in
/// `#minecraft:washed_away_by_fluids` and not `#minecraft:blocks_fluid_flow`,
/// and not a waterloggable block).
fn can_hold_any_fluid(key: &str, tags: &BlockTags) -> bool {
    let (base, props) = split_state(key);
    if matches!(base, "minecraft:water" | "minecraft:lava") {
        return true;
    }
    if property(props, "waterlogged").is_some() {
        return false;
    }
    if is_air_name(key, tags) {
        return true;
    }
    if !tags.is_empty() {
        tags.contains("minecraft:washed_away_by_fluids", base)
            && !tags.contains("minecraft:blocks_fluid_flow", base)
    } else {
        matches!(
            base,
            "minecraft:torch"
                | "minecraft:wall_torch"
                | "minecraft:short_grass"
                | "minecraft:tall_grass"
                | "minecraft:white_carpet"
                | "minecraft:snow"
                | "minecraft:dandelion"
                | "minecraft:poppy"
                | "minecraft:rail"
                | "minecraft:redstone_wire"
                | "minecraft:lever"
        )
    }
}

/// Whether `key` is solid enough underneath to support infinite source creation.
fn is_solid_for_source_conversion(key: &str, kind: Option<StateKind>, tags: &BlockTags) -> bool {
    let (base, _) = split_state(key);
    if matches!(base, "minecraft:water" | "minecraft:lava") || is_air_name(key, tags) {
        return false;
    }
    if !tags.is_empty() {
        tags.contains("minecraft:blocks_motion", base)
    } else {
        matches!(kind, Some(StateKind::Solid | StateKind::Leaves))
    }
}

/// Whether a block state has a full solid face on `face` that prevents fluid
/// from passing out of (or into) a waterlogged block across that face.
fn occludes_face(key: &str, face: Dir) -> bool {
    let (base, props) = split_state(key);
    if base.ends_with("_slab") {
        return match property(props, "type") {
            Some("bottom") => face == Dir::Down,
            Some("top") => face == Dir::Up,
            Some("double") => true,
            _ => false,
        };
    }
    if base.ends_with("_trapdoor") {
        return match (property(props, "open"), property(props, "half")) {
            (Some("false"), Some("bottom")) => face == Dir::Down,
            (Some("false"), Some("top")) => face == Dir::Up,
            (Some("true"), _) => property(props, "facing")
                .and_then(Dir::from_name)
                .is_some_and(|facing| face == facing.opposite()),
            _ => false,
        };
    }
    if base.ends_with("_stairs") {
        let half = property(props, "half");
        if (half == Some("bottom") && face == Dir::Down) || (half == Some("top") && face == Dir::Up)
        {
            return true;
        }
        let Some(facing) = property(props, "facing").and_then(Dir::from_name) else {
            return false;
        };
        return match property(props, "shape") {
            Some("straight") | None => face == facing,
            Some("inner_left") => face == facing || face == facing.ccw(),
            Some("inner_right") => face == facing || face == facing.cw(),
            _ => false,
        };
    }
    false
}

/// World Event packet (`minecraft:level_event`).
pub(super) fn level_event_packet(
    event: i32,
    (x, y, z): (i32, i32, i32),
    data: i32,
    disable_relative_volume: bool,
) -> Packet {
    let mut body = Vec::with_capacity(17);
    body.extend(event.to_be_bytes());
    body.extend(pack_block_position(x, y, z).to_be_bytes());
    body.extend(data.to_be_bytes());
    body.push(u8::from(disable_relative_volume));
    Packet {
        id: clientbound::LEVEL_EVENT,
        body,
    }
}

impl Game {
    /// Broadcasts a World Event to every player who has `pos`'s chunk.
    pub(super) fn broadcast_level_event(
        &self,
        event: i32,
        pos: (i32, i32, i32),
        data: i32,
        disable_relative_volume: bool,
    ) {
        let chunk = chunk_of(f64::from(pos.0), f64::from(pos.2));
        let packet = Arc::new(level_event_packet(
            event,
            pos,
            data,
            disable_relative_volume,
        ));
        for player in self.players.values() {
            if player.view.has_sent(chunk) {
                player.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    fn state_name_at(&self, (x, y, z): (i32, i32, i32)) -> Option<&str> {
        let state = self.store.block(x, y, z)?;
        self.source.tables.state_name(state)
    }

    fn fluid_at(&self, pos: (i32, i32, i32)) -> Option<FluidState> {
        self.state_name_at(pos).and_then(fluid_state_of_name)
    }

    fn state_id_for_fluid(&self, fluid: FluidState) -> Option<u32> {
        self.source
            .tables
            .state(&fluid.state_key())
            .or_else(|_| self.source.tables.state(fluid.kind.block_name()))
            .ok()
            .map(|entry| entry.id)
    }

    /// Checks whether a lava block at `pos` is touching water on any horizontal
    /// face or from above, turning it immediately into obsidian (if source) or
    /// cobblestone (if flowing) with the fizz world event.
    pub(super) fn react_lava_with_water(&mut self, pos: (i32, i32, i32)) -> bool {
        let Some(fluid) = self.fluid_at(pos) else {
            return false;
        };
        if fluid.kind != FluidKind::Lava {
            return false;
        }
        let touches_water = MIX_DIRS.iter().any(|dir| {
            self.fluid_at(dir.step(pos))
                .is_some_and(|other| other.kind == FluidKind::Water)
        });
        if !touches_water {
            return false;
        }
        let target_name = if fluid.source {
            "minecraft:obsidian"
        } else {
            "minecraft:cobblestone"
        };
        let Ok(target_state) = self.source.tables.state(target_name) else {
            return false;
        };
        if self.set_block(pos, target_state.id) {
            self.broadcast_level_event(LEVEL_EVENT_LAVA_FIZZ, pos, 0, false);
            true
        } else {
            false
        }
    }

    /// Executes one scheduled fluid tick.
    pub(super) fn tick_fluid(&mut self, pos: (i32, i32, i32), scheduled_target: &str) {
        let Some(mut fluid) = self.fluid_at(pos) else {
            return;
        };
        if fluid.kind.target_name(fluid.source) != scheduled_target {
            return;
        }
        if !fluid.source {
            match self.compute_flowing_state(pos, fluid.kind) {
                None => {
                    let air = self.source.tables.air_state();
                    self.set_block(pos, air);
                    return;
                }
                Some(new_fluid) => {
                    if new_fluid != fluid {
                        fluid = new_fluid;
                        if let Some(id) = self.state_id_for_fluid(new_fluid) {
                            self.set_block(pos, id);
                        }
                        self.schedule_fluid_tick(
                            pos,
                            new_fluid.kind.target_name(new_fluid.source),
                            new_fluid.kind.tick_delay(),
                            NORMAL_PRIORITY,
                        );
                    }
                }
            }
        }
        self.spread_fluid(pos, fluid);
    }

    /// Computes what fluid state a non-source cell at `pos` should have based
    /// on its loaded orthogonal neighbours.
    fn compute_flowing_state(&self, pos: (i32, i32, i32), kind: FluidKind) -> Option<FluidState> {
        let self_name = self.state_name_at(pos)?;
        let mut max_amount: u8 = 0;
        let mut adjacent_sources: u8 = 0;
        for dir in COMPASS {
            let n_pos = dir.step(pos);
            let Some(n_name) = self.state_name_at(n_pos) else {
                continue;
            };
            if occludes_face(self_name, dir) || occludes_face(n_name, dir.opposite()) {
                continue;
            }
            if let Some(n_fluid) = fluid_state_of_name(n_name)
                && n_fluid.kind == kind
            {
                if n_fluid.source {
                    adjacent_sources += 1;
                }
                max_amount = max_amount.max(n_fluid.amount);
            }
        }
        if kind.can_convert_to_source(self.fluid_rules) && adjacent_sources >= 2 {
            let below_pos = Dir::Down.step(pos);
            if let Some(below_id) = self.store.block(below_pos.0, below_pos.1, below_pos.2)
                && let Some(below_name) = self.source.tables.state_name(below_id)
            {
                let below_solid = is_solid_for_source_conversion(
                    below_name,
                    self.source.tables.kind(below_id),
                    &self.block_tags,
                );
                let below_same_source =
                    fluid_state_of_name(below_name).is_some_and(|f| f.kind == kind && f.source);
                if below_solid || below_same_source {
                    return Some(FluidState::source(kind));
                }
            }
        }
        let above_pos = Dir::Up.step(pos);
        if let Some(above_name) = self.state_name_at(above_pos)
            && !occludes_face(above_name, Dir::Down)
            && !occludes_face(self_name, Dir::Up)
            && fluid_state_of_name(above_name).is_some_and(|f| f.kind == kind)
        {
            return Some(FluidState::falling(kind));
        }
        let next_amount = max_amount.saturating_sub(kind.drop_off());
        if next_amount == 0 {
            None
        } else {
            Some(FluidState::flowing(kind, next_amount))
        }
    }

    /// Spreads `fluid` at `pos` downward and/or sideways.
    fn spread_fluid(&mut self, pos: (i32, i32, i32), fluid: FluidState) {
        let Some(self_name) = self.state_name_at(pos).map(str::to_owned) else {
            return;
        };
        let below_pos = Dir::Down.step(pos);
        let below_name = self.state_name_at(below_pos).map(str::to_owned);
        if let Some(below_name) = below_name {
            let wall_open =
                !occludes_face(&self_name, Dir::Down) && !occludes_face(&below_name, Dir::Up);
            let below_fluid = fluid_state_of_name(&below_name);
            // Lava flowing down into water turns the water block into stone.
            if fluid.kind == FluidKind::Lava
                && wall_open
                && below_fluid.is_some_and(|f| f.kind == FluidKind::Water)
                && split_state(&below_name).0 == "minecraft:water"
            {
                if let Ok(stone) = self.source.tables.state("minecraft:stone")
                    && self.set_block(below_pos, stone.id)
                {
                    self.broadcast_level_event(LEVEL_EVENT_LAVA_FIZZ, below_pos, 0, false);
                }
                return;
            }
            let falling = FluidState::falling(fluid.kind);
            if wall_open && self.can_spread_into(&below_name, below_fluid, falling) {
                self.place_fluid(below_pos, &below_name, falling);
                if self.source_neighbor_count(pos, fluid.kind) >= 3 {
                    self.spread_sideways(pos, fluid);
                }
                return;
            }
            let drops_down = self.can_drop_into(&self_name, &below_name, fluid.kind);
            if fluid.source || !drops_down {
                self.spread_sideways(pos, fluid);
            }
        }
    }

    fn source_neighbor_count(&self, pos: (i32, i32, i32), kind: FluidKind) -> u8 {
        COMPASS
            .iter()
            .filter(|dir| {
                self.fluid_at(dir.step(pos))
                    .is_some_and(|f| f.kind == kind && f.source)
            })
            .count() as u8
    }

    fn can_spread_into(
        &self,
        target_name: &str,
        target_fluid: Option<FluidState>,
        incoming: FluidState,
    ) -> bool {
        if let Some(existing) = target_fluid {
            if existing.kind != incoming.kind || existing.source {
                return false;
            }
            if existing.falling && incoming.falling {
                return false;
            }
            if !incoming.falling && existing.amount >= incoming.amount {
                return false;
            }
            return split_state(target_name).0 == incoming.kind.block_name();
        }
        can_hold_any_fluid(target_name, &self.block_tags)
    }

    fn can_search_through(&self, pos: (i32, i32, i32), kind: FluidKind) -> bool {
        let Some(name) = self.state_name_at(pos) else {
            return false;
        };
        if let Some(existing) = fluid_state_of_name(name)
            && existing.kind == kind
            && existing.source
        {
            return false;
        }
        can_hold_any_fluid(name, &self.block_tags)
    }

    fn can_drop_into(&self, cell_name: &str, below_name: &str, kind: FluidKind) -> bool {
        if occludes_face(cell_name, Dir::Down) || occludes_face(below_name, Dir::Up) {
            return false;
        }
        if let Some(below_fluid) = fluid_state_of_name(below_name)
            && below_fluid.kind == kind
        {
            return true;
        }
        can_hold_any_fluid(below_name, &self.block_tags)
    }

    fn can_drop_below(&self, pos: (i32, i32, i32), kind: FluidKind) -> bool {
        match (
            self.state_name_at(pos),
            self.state_name_at(Dir::Down.step(pos)),
        ) {
            (Some(cell_name), Some(below_name)) => self.can_drop_into(cell_name, below_name, kind),
            _ => false,
        }
    }

    /// Breadth-first search over passable cells on `start`'s horizontal plane
    /// for the fewest steps (`0..=radius`) to a cell that can drop downward,
    /// without routing back through `origin`.
    fn nearest_drop_distance(
        &self,
        origin: (i32, i32, i32),
        start: (i32, i32, i32),
        kind: FluidKind,
    ) -> Option<u8> {
        let radius = kind.drop_search_radius();
        let mut visited: HashSet<(i32, i32, i32)> = HashSet::new();
        let mut frontier: VecDeque<((i32, i32, i32), u8)> = VecDeque::new();
        visited.insert(origin);
        visited.insert(start);
        frontier.push_back((start, 0));

        while let Some((cell, dist)) = frontier.pop_front() {
            if self.can_drop_below(cell, kind) {
                return Some(dist);
            }
            if dist >= radius {
                continue;
            }
            let Some(cell_name) = self.state_name_at(cell) else {
                continue;
            };
            for dir in COMPASS {
                let next = dir.step(cell);
                if visited.contains(&next) {
                    continue;
                }
                let Some(next_name) = self.state_name_at(next) else {
                    continue;
                };
                if occludes_face(cell_name, dir) || occludes_face(next_name, dir.opposite()) {
                    continue;
                }
                if !self.can_search_through(next, kind) {
                    continue;
                }
                visited.insert(next);
                frontier.push_back((next, dist + 1));
            }
        }
        None
    }

    /// Spreads `fluid` at `pos` into the open horizontal neighbours that tie
    /// for the shortest path to a drop-off, or into all open horizontal
    /// neighbours if no drop-off lies within the search horizon.
    fn spread_sideways(&mut self, pos: (i32, i32, i32), fluid: FluidState) {
        let outgoing = if fluid.falling {
            MAX_FLUID_AMOUNT.saturating_sub(fluid.kind.drop_off())
        } else {
            fluid.amount.saturating_sub(fluid.kind.drop_off())
        };
        if outgoing == 0 {
            return;
        }
        let Some(origin_name) = self.state_name_at(pos).map(str::to_owned) else {
            return;
        };

        let mut candidates: Vec<(Dir, FluidState, Option<u8>)> = Vec::with_capacity(4);
        for dir in COMPASS {
            let nbr = dir.step(pos);
            let Some(nbr_name) = self.state_name_at(nbr) else {
                continue;
            };
            if occludes_face(&origin_name, dir) || occludes_face(nbr_name, dir.opposite()) {
                continue;
            }
            if !self.can_search_through(nbr, fluid.kind) {
                continue;
            }
            let Some(next_fluid) = self.compute_flowing_state(nbr, fluid.kind) else {
                continue;
            };
            let dist = self.nearest_drop_distance(pos, nbr, fluid.kind);
            candidates.push((dir, next_fluid, dist));
        }

        let shortest = candidates.iter().filter_map(|&(_, _, dist)| dist).min();
        for (dir, next_fluid, dist) in candidates {
            if shortest.is_some() && dist != shortest {
                continue;
            }
            let target = dir.step(pos);
            let Some(target_name) = self.state_name_at(target).map(str::to_owned) else {
                continue;
            };
            let target_fluid = fluid_state_of_name(&target_name);
            if target_fluid.is_some_and(|existing| existing.kind == fluid.kind) {
                continue;
            }
            if self.can_spread_into(&target_name, target_fluid, next_fluid) {
                self.place_fluid(target, &target_name, next_fluid);
            }
        }
    }

    /// Replaces `target` with `incoming`, washing away non-air/non-fluid blocks
    /// (water drops their loot, lava destroys them with the fizz event).
    fn place_fluid(&mut self, target: (i32, i32, i32), target_name: &str, incoming: FluidState) {
        let Some(new_state) = self.state_id_for_fluid(incoming) else {
            return;
        };
        let washed = !is_air_name(target_name, &self.block_tags)
            && !matches!(
                split_state(target_name).0,
                "minecraft:water" | "minecraft:lava"
            );
        let old_state = self.store.block(target.0, target.1, target.2);
        if washed {
            match incoming.kind {
                FluidKind::Water => {
                    if let Some(old_id) = old_state {
                        self.drop_block_loot_without_tool(target, old_id);
                    }
                }
                FluidKind::Lava => {
                    self.broadcast_level_event(LEVEL_EVENT_LAVA_FIZZ, target, 0, false);
                }
            }
        }
        self.set_block(target, new_state);
    }
}

#[cfg(test)]
mod tests;
