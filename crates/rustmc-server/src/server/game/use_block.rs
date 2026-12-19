//! Using switchable blocks: doors, trapdoors, fence gates, levers and buttons.
//!
//! Why: right-clicking interactive blocks should toggle them instead of placing
//! the held block (except when sneaking while holding an item), update nearby
//! viewers and play the matching sound.
//! Done: wooden and copper doors (both halves together), wooden and copper
//! trapdoors, wooden fence gates (opening away from the player's facing yaw),
//! levers, wooden and stone buttons with delayed release (30 and 20 ticks),
//! iron doors and trapdoors left closed to hand clicks, sneak bypass via
//! `Player Input`, sound packets with actor exclusion matching vanilla.
//! Not done: redstone signal propagation, arrow activation of wooden buttons,
//! door/trapdoor swing animation broadcast, chests and crafting tables (handled
//! in later parts).
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Player Input,
//! Sound Effect); all block families, sound names, volumes, pitches, actor
//! sound exclusion, yaw boundaries, sneak rules and button timings were
//! measured against the official Java 26.3 server (docs/PROVENANCE.md).

use std::sync::Arc;

use super::blocks::within_reach;
use super::later::Action;
use super::{Game, reason};
use crate::discovery_java::actions::UseItemOn;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::world::inventory::OFF_HAND_SLOT;

/// Bit 5 (`0x20`) of `Player Input`: shift / sneaking.
const INPUT_SNEAK: u8 = 0x20;
/// `SoundSource.BLOCKS` ordinal in clientbound `Sound Effect`.
const SOUND_SOURCE_BLOCKS: u32 = 4;
/// Base hearing range in blocks for sounds of volume `<= 1.0`.
pub(super) const SOUND_BASE_RANGE: f64 = 16.0;
/// Fixed-point position multiplier in clientbound `Sound Effect` (1/8 block).
const SOUND_COORD_SCALE: f64 = 8.0;

/// Press duration of stone and polished blackstone buttons, in game ticks.
pub const STONE_BUTTON_TICKS: u64 = 20;
/// Press duration of wooden buttons, in game ticks.
pub const WOOD_BUTTON_TICKS: u64 = 30;

/// Volume of doors, trapdoors, fence gates and buttons.
const SWITCH_VOLUME: f32 = 1.0;
/// Volume of lever clicks, measured on the official 26.3 server.
const LEVER_VOLUME: f32 = 0.3;
/// Pitch of a lever switching on (`powered=true`).
const LEVER_ON_PITCH: f32 = 0.6;
/// Pitch of a lever switching off (`powered=false`).
const LEVER_OFF_PITCH: f32 = 0.5;
/// Pitch of button click sounds.
const BUTTON_PITCH: f32 = 1.0;
/// Base and random span of door/trapdoor/fence-gate sound pitch (`0.9..1.0`).
const DOOR_PITCH_BASE: f32 = 0.9;
const DOOR_PITCH_SPAN: f32 = 0.1;

/// Cardinal horizontal direction used by fence gate opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Facing {
    North,
    South,
    East,
    West,
}

impl Facing {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "north" => Self::North,
            "south" => Self::South,
            "east" => Self::East,
            "west" => Self::West,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::South => "south",
            Self::East => "east",
            Self::West => "west",
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::South => Self::North,
            Self::East => Self::West,
            Self::West => Self::East,
        }
    }

    /// Horizontal facing direction from a player's yaw in degrees.
    ///
    /// Verified at every ±45° / ±135° boundary against the official 26.3 server:
    /// `floor(yaw / 90 + 0.5) mod 4` maps 0=south, 1=west, 2=north, 3=east.
    fn from_yaw(yaw: f32) -> Self {
        let quadrant = ((f64::from(yaw) / 90.0 + 0.5).floor() as i64).rem_euclid(4);
        match quadrant {
            0 => Self::South,
            1 => Self::West,
            2 => Self::North,
            _ => Self::East,
        }
    }
}

/// Wood/material sound family for switchable blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Material {
    Wood,
    Cherry,
    Bamboo,
    NetherWood,
    Copper,
    Stone,
}

/// What kind of switchable block a block name belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SwitchKind {
    Door(Material),
    Trapdoor(Material),
    FenceGate(Material),
    Lever,
    Button(Material),
}

fn wood_material(prefix: &str) -> Material {
    match prefix {
        "cherry" => Material::Cherry,
        "bamboo" => Material::Bamboo,
        "crimson" | "warped" => Material::NetherWood,
        _ => Material::Wood,
    }
}

fn is_copper_prefix(prefix: &str) -> bool {
    prefix == "copper" || prefix.ends_with("_copper")
}

/// Classifies a bare block identifier (`minecraft:...`). Iron doors and
/// trapdoors return `None` because they do not open by hand.
fn classify(base: &str) -> Option<SwitchKind> {
    let name = base.strip_prefix("minecraft:")?;
    if name == "lever" {
        return Some(SwitchKind::Lever);
    }
    if let Some(prefix) = name.strip_suffix("_door") {
        if prefix == "iron" {
            return None;
        }
        let mat = if is_copper_prefix(prefix) {
            Material::Copper
        } else {
            wood_material(prefix)
        };
        return Some(SwitchKind::Door(mat));
    }
    if let Some(prefix) = name.strip_suffix("_trapdoor") {
        if prefix == "iron" {
            return None;
        }
        let mat = if is_copper_prefix(prefix) {
            Material::Copper
        } else {
            wood_material(prefix)
        };
        return Some(SwitchKind::Trapdoor(mat));
    }
    if let Some(prefix) = name.strip_suffix("_fence_gate") {
        return Some(SwitchKind::FenceGate(wood_material(prefix)));
    }
    if let Some(prefix) = name.strip_suffix("_button") {
        let mat = match prefix {
            "stone" | "polished_blackstone" => Material::Stone,
            _ => wood_material(prefix),
        };
        return Some(SwitchKind::Button(mat));
    }
    None
}

/// Sound event name for toggling `kind` to its new active/open state `on`.
fn sound_name(kind: SwitchKind, on: bool) -> &'static str {
    match (kind, on) {
        (SwitchKind::Door(Material::Wood), true) => "minecraft:block.wooden_door.open",
        (SwitchKind::Door(Material::Wood), false) => "minecraft:block.wooden_door.close",
        (SwitchKind::Door(Material::Cherry), true) => "minecraft:block.cherry_wood_door.open",
        (SwitchKind::Door(Material::Cherry), false) => "minecraft:block.cherry_wood_door.close",
        (SwitchKind::Door(Material::Bamboo), true) => "minecraft:block.bamboo_wood_door.open",
        (SwitchKind::Door(Material::Bamboo), false) => "minecraft:block.bamboo_wood_door.close",
        (SwitchKind::Door(Material::NetherWood), true) => "minecraft:block.nether_wood_door.open",
        (SwitchKind::Door(Material::NetherWood), false) => "minecraft:block.nether_wood_door.close",
        (SwitchKind::Door(Material::Copper), true) => "minecraft:block.copper_door.open",
        (SwitchKind::Door(Material::Copper), false) => "minecraft:block.copper_door.close",
        (SwitchKind::Door(Material::Stone), true) => "minecraft:block.wooden_door.open",
        (SwitchKind::Door(Material::Stone), false) => "minecraft:block.wooden_door.close",
        (SwitchKind::Trapdoor(Material::Wood), true) => "minecraft:block.wooden_trapdoor.open",
        (SwitchKind::Trapdoor(Material::Wood), false) => "minecraft:block.wooden_trapdoor.close",
        (SwitchKind::Trapdoor(Material::Cherry), true) => {
            "minecraft:block.cherry_wood_trapdoor.open"
        }
        (SwitchKind::Trapdoor(Material::Cherry), false) => {
            "minecraft:block.cherry_wood_trapdoor.close"
        }
        (SwitchKind::Trapdoor(Material::Bamboo), true) => {
            "minecraft:block.bamboo_wood_trapdoor.open"
        }
        (SwitchKind::Trapdoor(Material::Bamboo), false) => {
            "minecraft:block.bamboo_wood_trapdoor.close"
        }
        (SwitchKind::Trapdoor(Material::NetherWood), true) => {
            "minecraft:block.nether_wood_trapdoor.open"
        }
        (SwitchKind::Trapdoor(Material::NetherWood), false) => {
            "minecraft:block.nether_wood_trapdoor.close"
        }
        (SwitchKind::Trapdoor(Material::Copper), true) => "minecraft:block.copper_trapdoor.open",
        (SwitchKind::Trapdoor(Material::Copper), false) => "minecraft:block.copper_trapdoor.close",
        (SwitchKind::Trapdoor(Material::Stone), true) => "minecraft:block.wooden_trapdoor.open",
        (SwitchKind::Trapdoor(Material::Stone), false) => "minecraft:block.wooden_trapdoor.close",
        (SwitchKind::FenceGate(Material::Wood), true) => "minecraft:block.fence_gate.open",
        (SwitchKind::FenceGate(Material::Wood), false) => "minecraft:block.fence_gate.close",
        (SwitchKind::FenceGate(Material::Cherry), true) => {
            "minecraft:block.cherry_wood_fence_gate.open"
        }
        (SwitchKind::FenceGate(Material::Cherry), false) => {
            "minecraft:block.cherry_wood_fence_gate.close"
        }
        (SwitchKind::FenceGate(Material::Bamboo), true) => {
            "minecraft:block.bamboo_wood_fence_gate.open"
        }
        (SwitchKind::FenceGate(Material::Bamboo), false) => {
            "minecraft:block.bamboo_wood_fence_gate.close"
        }
        (SwitchKind::FenceGate(Material::NetherWood), true) => {
            "minecraft:block.nether_wood_fence_gate.open"
        }
        (SwitchKind::FenceGate(Material::NetherWood), false) => {
            "minecraft:block.nether_wood_fence_gate.close"
        }
        (SwitchKind::FenceGate(Material::Copper | Material::Stone), true) => {
            "minecraft:block.fence_gate.open"
        }
        (SwitchKind::FenceGate(Material::Copper | Material::Stone), false) => {
            "minecraft:block.fence_gate.close"
        }
        (SwitchKind::Lever, _) => "minecraft:block.lever.click",
        (SwitchKind::Button(Material::Stone), true) => "minecraft:block.stone_button.click_on",
        (SwitchKind::Button(Material::Stone), false) => "minecraft:block.stone_button.click_off",
        (SwitchKind::Button(Material::Cherry), true) => {
            "minecraft:block.cherry_wood_button.click_on"
        }
        (SwitchKind::Button(Material::Cherry), false) => {
            "minecraft:block.cherry_wood_button.click_off"
        }
        (SwitchKind::Button(Material::Bamboo), true) => {
            "minecraft:block.bamboo_wood_button.click_on"
        }
        (SwitchKind::Button(Material::Bamboo), false) => {
            "minecraft:block.bamboo_wood_button.click_off"
        }
        (SwitchKind::Button(Material::NetherWood), true) => {
            "minecraft:block.nether_wood_button.click_on"
        }
        (SwitchKind::Button(Material::NetherWood), false) => {
            "minecraft:block.nether_wood_button.click_off"
        }
        (SwitchKind::Button(Material::Wood | Material::Copper), true) => {
            "minecraft:block.wooden_button.click_on"
        }
        (SwitchKind::Button(Material::Wood | Material::Copper), false) => {
            "minecraft:block.wooden_button.click_off"
        }
    }
}

/// Splits `"minecraft:foo[a=1,b=2]"` into `("minecraft:foo", "a=1,b=2")`.
pub(super) fn split_state(name: &str) -> (&str, &str) {
    match name.split_once('[') {
        Some((base, rest)) => (base, rest.strip_suffix(']').unwrap_or(rest)),
        None => (name, ""),
    }
}

/// Reads a single property value from `"a=1,b=2"`.
pub(super) fn prop<'a>(props: &'a str, key: &str) -> Option<&'a str> {
    props.split(',').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

/// Builds a new state string from `base` and `props` with the given key/value
/// replacements applied.
pub(super) fn with_props(base: &str, props: &str, updates: &[(&str, &str)]) -> String {
    let mut parts = Vec::new();
    for pair in props.split(',').filter(|p| !p.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            let value = updates
                .iter()
                .find(|(uk, _)| *uk == k)
                .map_or(v, |(_, uv)| *uv);
            parts.push(format!("{k}={value}"));
        }
    }
    if parts.is_empty() {
        base.to_owned()
    } else {
        format!("{base}[{}]", parts.join(","))
    }
}

/// Computes the next facing of a fence gate when opening from `current` while
/// the clicking player looks towards `player_facing`.
fn opened_gate_facing(current: Facing, player_facing: Facing) -> Facing {
    if current == player_facing.opposite() {
        player_facing
    } else {
        current
    }
}

/// The centre of block `pos`, in blocks.
pub(super) fn block_centre(pos: (i32, i32, i32)) -> [f64; 3] {
    [pos.0, pos.1, pos.2].map(|axis| f64::from(axis) + 0.5)
}

/// Builds a clientbound `Sound Effect` packet at `at`, in blocks.
pub(super) fn sound_packet(
    sound_id: u32,
    at: [f64; 3],
    volume: f32,
    pitch: f32,
    seed: i64,
) -> Packet {
    let mut body = Vec::new();
    // Holder<SoundEvent>: 1-based registry id (0 indicates an inline name).
    put_varint(sound_id.saturating_add(1), &mut body);
    put_varint(SOUND_SOURCE_BLOCKS, &mut body);
    for axis in at {
        // Saturating float-to-int conversion; the client reads 1/8 blocks.
        body.extend(((axis * SOUND_COORD_SCALE).floor() as i32).to_be_bytes());
    }
    body.extend(volume.to_be_bytes());
    body.extend(pitch.to_be_bytes());
    body.extend(seed.to_be_bytes());
    Packet {
        id: clientbound::SOUND,
        body,
    }
}

impl Game {
    /// Serverbound `Player Input`: records whether the player is sneaking.
    pub(super) fn player_input(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let [flags] = body else {
            return Err(reason::BAD_PACKET);
        };
        let changed = self.players.get_mut(&id).and_then(|player| {
            let now = flags & INPUT_SNEAK != 0;
            let diff = player.sneaking != now;
            player.sneaking = now;
            diff.then_some((player.entity_id, now))
        });
        if let Some((entity_id, sneaking)) = changed {
            self.broadcast_sneak(id, entity_id, sneaking);
        }
        Ok(())
    }

    /// Tries to use the clicked block. Returns `true` when the click was
    /// handled (and acknowledged), so `use_item_on` must not place a block.
    pub(super) fn try_use_block(&mut self, id: ConnectionId, action: &UseItemOn) -> bool {
        let Some(player) = self.players.get(&id) else {
            return false;
        };
        if player.health.dead || player.game_mode == GameMode::Spectator {
            return false;
        }
        // Sneaking with an item in either hand bypasses block interaction so
        // the player can place blocks against doors, buttons, levers, etc.
        let holding_anything = player.inventory.held_item().is_some()
            || player.inventory.get_slot(OFF_HAND_SLOT).is_some();
        if player.sneaking && holding_anything {
            return false;
        }
        if !within_reach(player.position, player.game_mode, action.pos) {
            return false;
        }
        let yaw = player.yaw;
        let Some(current) = self.store.block(action.pos.0, action.pos.1, action.pos.2) else {
            return false;
        };
        let Some(state_str) = self.source.tables.state_name(current).map(str::to_owned) else {
            return false;
        };
        let (base, props) = split_state(&state_str);
        if self.try_open_crafting_table(id, action.pos, action.sequence, base)
            || self.try_open_furnace(id, action.pos, action.sequence, base)
            || self.try_open_container(id, action.pos, action.sequence, base, props)
        {
            return true;
        }
        let Some(kind) = classify(base) else {
            return false;
        };
        match kind {
            SwitchKind::Door(_) => self.toggle_door(id, action, base, props, kind),
            SwitchKind::Trapdoor(_) => self.toggle_trapdoor(id, action, base, props, kind),
            SwitchKind::FenceGate(_) => self.toggle_fence_gate(id, action, base, props, kind, yaw),
            SwitchKind::Lever => self.toggle_lever(id, action, base, props),
            SwitchKind::Button(mat) => self.press_button(id, action, base, props, kind, mat),
        }
    }

    fn toggle_door(
        &mut self,
        id: ConnectionId,
        action: &UseItemOn,
        base: &str,
        props: &str,
        kind: SwitchKind,
    ) -> bool {
        let Some(open) = prop(props, "open") else {
            return false;
        };
        let now_open = open != "true";
        let open_str = if now_open { "true" } else { "false" };
        let next_key = with_props(base, props, &[("open", open_str)]);
        let Ok(next) = self.source.tables.state(&next_key) else {
            return false;
        };
        if !self.set_block(action.pos, next.id) {
            return false;
        }
        let other = match prop(props, "half") {
            Some("lower") => Some(((action.pos.0, action.pos.1 + 1, action.pos.2), "upper")),
            Some("upper") => Some(((action.pos.0, action.pos.1 - 1, action.pos.2), "lower")),
            _ => None,
        };
        if let Some((other_pos, expected_half)) = other
            && let Some(other_id) = self.store.block(other_pos.0, other_pos.1, other_pos.2)
            && let Some(other_name) = self.source.tables.state_name(other_id).map(str::to_owned)
        {
            let (other_base, other_props) = split_state(&other_name);
            if other_base == base && prop(other_props, "half") == Some(expected_half) {
                let other_next_key = with_props(other_base, other_props, &[("open", open_str)]);
                if let Ok(other_next) = self.source.tables.state(&other_next_key) {
                    let _ = self.set_block(other_pos, other_next.id);
                }
            }
        }
        if let Some(player) = self.players.get(&id) {
            player.acknowledge(action.sequence);
        }
        let pitch = self.door_pitch();
        self.play_block_sound(
            sound_name(kind, now_open),
            action.pos,
            SWITCH_VOLUME,
            pitch,
            Some(id),
        );
        true
    }

    fn toggle_trapdoor(
        &mut self,
        id: ConnectionId,
        action: &UseItemOn,
        base: &str,
        props: &str,
        kind: SwitchKind,
    ) -> bool {
        let Some(open) = prop(props, "open") else {
            return false;
        };
        let now_open = open != "true";
        let open_str = if now_open { "true" } else { "false" };
        let next_key = with_props(base, props, &[("open", open_str)]);
        let Ok(next) = self.source.tables.state(&next_key) else {
            return false;
        };
        if !self.set_block(action.pos, next.id) {
            return false;
        }
        if let Some(player) = self.players.get(&id) {
            player.acknowledge(action.sequence);
        }
        let pitch = self.door_pitch();
        self.play_block_sound(
            sound_name(kind, now_open),
            action.pos,
            SWITCH_VOLUME,
            pitch,
            Some(id),
        );
        true
    }

    fn toggle_fence_gate(
        &mut self,
        id: ConnectionId,
        action: &UseItemOn,
        base: &str,
        props: &str,
        kind: SwitchKind,
        yaw: f32,
    ) -> bool {
        let Some(open) = prop(props, "open") else {
            return false;
        };
        let Some(current_facing) = prop(props, "facing").and_then(Facing::parse) else {
            return false;
        };
        let now_open = open != "true";
        let next_key = if now_open {
            let facing = opened_gate_facing(current_facing, Facing::from_yaw(yaw));
            with_props(
                base,
                props,
                &[("open", "true"), ("facing", facing.as_str())],
            )
        } else {
            with_props(base, props, &[("open", "false")])
        };
        let Ok(next) = self.source.tables.state(&next_key) else {
            return false;
        };
        if !self.set_block(action.pos, next.id) {
            return false;
        }
        if let Some(player) = self.players.get(&id) {
            player.acknowledge(action.sequence);
        }
        let pitch = self.door_pitch();
        self.play_block_sound(
            sound_name(kind, now_open),
            action.pos,
            SWITCH_VOLUME,
            pitch,
            Some(id),
        );
        true
    }

    fn toggle_lever(
        &mut self,
        id: ConnectionId,
        action: &UseItemOn,
        base: &str,
        props: &str,
    ) -> bool {
        let Some(powered) = prop(props, "powered") else {
            return false;
        };
        let now_powered = powered != "true";
        let powered_str = if now_powered { "true" } else { "false" };
        let next_key = with_props(base, props, &[("powered", powered_str)]);
        let Ok(next) = self.source.tables.state(&next_key) else {
            return false;
        };
        if !self.set_block(action.pos, next.id) {
            return false;
        }
        if let Some(player) = self.players.get(&id) {
            player.acknowledge(action.sequence);
        }
        let pitch = if now_powered {
            LEVER_ON_PITCH
        } else {
            LEVER_OFF_PITCH
        };
        // Official server sends the lever click sound to everyone, actor included.
        self.play_block_sound(
            sound_name(SwitchKind::Lever, now_powered),
            action.pos,
            LEVER_VOLUME,
            pitch,
            None,
        );
        true
    }

    fn press_button(
        &mut self,
        id: ConnectionId,
        action: &UseItemOn,
        base: &str,
        props: &str,
        kind: SwitchKind,
        mat: Material,
    ) -> bool {
        let Some(powered) = prop(props, "powered") else {
            return false;
        };
        if powered == "true" {
            // Already pressed: consume the click so no block is placed, without
            // replaying the sound or resetting the release timer.
            if let Some(player) = self.players.get(&id) {
                player.acknowledge(action.sequence);
            }
            return true;
        }
        let next_key = with_props(base, props, &[("powered", "true")]);
        let Ok(next) = self.source.tables.state(&next_key) else {
            return false;
        };
        if !self.set_block(action.pos, next.id) {
            return false;
        }
        let delay = if mat == Material::Stone {
            STONE_BUTTON_TICKS
        } else {
            WOOD_BUTTON_TICKS
        };
        self.later.schedule(
            self.tick.saturating_add(delay),
            action.pos,
            Action::ReleaseButton,
        );
        if let Some(player) = self.players.get(&id) {
            player.acknowledge(action.sequence);
        }
        self.play_block_sound(
            sound_name(kind, true),
            action.pos,
            SWITCH_VOLUME,
            BUTTON_PITCH,
            Some(id),
        );
        true
    }

    /// Runs any delayed block actions due on the current tick.
    pub(super) fn tick_later(&mut self) {
        let due = self.later.take_due(self.tick);
        for (pos, action) in due {
            match action {
                Action::ReleaseButton => self.release_button(pos),
            }
        }
    }

    fn release_button(&mut self, pos: (i32, i32, i32)) {
        let Some(current) = self.store.block(pos.0, pos.1, pos.2) else {
            return;
        };
        let Some(state_str) = self.source.tables.state_name(current).map(str::to_owned) else {
            return;
        };
        let (base, props) = split_state(&state_str);
        let Some(kind @ SwitchKind::Button(_)) = classify(base) else {
            return;
        };
        if prop(props, "powered") != Some("true") {
            return;
        }
        let next_key = with_props(base, props, &[("powered", "false")]);
        let Ok(next) = self.source.tables.state(&next_key) else {
            return;
        };
        if self.set_block(pos, next.id) {
            // Scheduled button release plays for everyone nearby, actor included.
            self.play_block_sound(
                sound_name(kind, false),
                pos,
                SWITCH_VOLUME,
                BUTTON_PITCH,
                None,
            );
        }
    }

    fn door_pitch(&mut self) -> f32 {
        DOOR_PITCH_BASE + self.random.next_float() * DOOR_PITCH_SPAN
    }

    /// Sends a block sound packet to every player within range, optionally
    /// excluding `exclude` (when the official server leaves the sound to the
    /// clicking client).
    pub(super) fn play_block_sound(
        &mut self,
        name: &str,
        pos: (i32, i32, i32),
        volume: f32,
        pitch: f32,
        exclude: Option<ConnectionId>,
    ) {
        self.play_sound_at(name, block_centre(pos), volume, pitch, exclude);
    }

    /// Sends a block-source sound at `at` to every player within range,
    /// except `exclude`.
    pub(super) fn play_sound_at(
        &mut self,
        name: &str,
        at: [f64; 3],
        volume: f32,
        pitch: f32,
        exclude: Option<ConnectionId>,
    ) {
        let Some(sound_id) = self.ids.sound_event_id(name) else {
            return;
        };
        let seed = self.random.next_long() as i64;
        let packet = Arc::new(sound_packet(sound_id, at, volume, pitch, seed));
        let range = f64::from(volume).max(1.0) * SOUND_BASE_RANGE;
        let range_sq = range * range;
        for (other, player) in &self.players {
            if Some(*other) == exclude {
                continue;
            }
            let dist_sq: f64 = player
                .position
                .iter()
                .zip(at)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            if dist_sq < range_sq {
                player.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_every_wood_copper_iron_and_stone_switch() {
        assert_eq!(classify("minecraft:iron_door"), None);
        assert_eq!(classify("minecraft:iron_trapdoor"), None);
        assert_eq!(classify("minecraft:stone"), None);
        assert_eq!(classify("minecraft:lever"), Some(SwitchKind::Lever));

        for wood in [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "pale_oak",
            "poplar",
        ] {
            assert_eq!(
                classify(&format!("minecraft:{wood}_door")),
                Some(SwitchKind::Door(Material::Wood))
            );
            assert_eq!(
                classify(&format!("minecraft:{wood}_trapdoor")),
                Some(SwitchKind::Trapdoor(Material::Wood))
            );
            assert_eq!(
                classify(&format!("minecraft:{wood}_fence_gate")),
                Some(SwitchKind::FenceGate(Material::Wood))
            );
            assert_eq!(
                classify(&format!("minecraft:{wood}_button")),
                Some(SwitchKind::Button(Material::Wood))
            );
        }
        assert_eq!(
            classify("minecraft:cherry_door"),
            Some(SwitchKind::Door(Material::Cherry))
        );
        assert_eq!(
            classify("minecraft:bamboo_trapdoor"),
            Some(SwitchKind::Trapdoor(Material::Bamboo))
        );
        assert_eq!(
            classify("minecraft:crimson_fence_gate"),
            Some(SwitchKind::FenceGate(Material::NetherWood))
        );
        assert_eq!(
            classify("minecraft:warped_button"),
            Some(SwitchKind::Button(Material::NetherWood))
        );
        for copper in [
            "copper",
            "exposed_copper",
            "weathered_copper",
            "oxidized_copper",
            "waxed_copper",
            "waxed_exposed_copper",
            "waxed_weathered_copper",
            "waxed_oxidized_copper",
        ] {
            assert_eq!(
                classify(&format!("minecraft:{copper}_door")),
                Some(SwitchKind::Door(Material::Copper))
            );
            assert_eq!(
                classify(&format!("minecraft:{copper}_trapdoor")),
                Some(SwitchKind::Trapdoor(Material::Copper))
            );
        }
        assert_eq!(
            classify("minecraft:stone_button"),
            Some(SwitchKind::Button(Material::Stone))
        );
        assert_eq!(
            classify("minecraft:polished_blackstone_button"),
            Some(SwitchKind::Button(Material::Stone))
        );
    }

    #[test]
    fn yaw_boundaries_match_measured_official_server_directions() {
        let cases = [
            (-136.0, Facing::North),
            (-135.0, Facing::East),
            (-46.0, Facing::East),
            (-45.0, Facing::South),
            (0.0, Facing::South),
            (44.0, Facing::South),
            (45.0, Facing::West),
            (134.0, Facing::West),
            (135.0, Facing::North),
            (180.0, Facing::North),
        ];
        for (yaw, expected) in cases {
            assert_eq!(Facing::from_yaw(yaw), expected, "yaw {yaw}");
        }
    }

    #[test]
    fn fence_gate_flips_only_when_facing_towards_player() {
        assert_eq!(
            opened_gate_facing(Facing::North, Facing::South),
            Facing::South
        );
        assert_eq!(
            opened_gate_facing(Facing::North, Facing::North),
            Facing::North
        );
        assert_eq!(
            opened_gate_facing(Facing::North, Facing::East),
            Facing::North
        );
        assert_eq!(
            opened_gate_facing(Facing::North, Facing::West),
            Facing::North
        );
        assert_eq!(opened_gate_facing(Facing::East, Facing::West), Facing::West);
        assert_eq!(opened_gate_facing(Facing::West, Facing::East), Facing::East);
    }

    #[test]
    fn sound_names_match_measured_26_3_events() {
        assert_eq!(
            sound_name(SwitchKind::Door(Material::Wood), true),
            "minecraft:block.wooden_door.open"
        );
        assert_eq!(
            sound_name(SwitchKind::Door(Material::Copper), false),
            "minecraft:block.copper_door.close"
        );
        assert_eq!(
            sound_name(SwitchKind::Trapdoor(Material::Cherry), true),
            "minecraft:block.cherry_wood_trapdoor.open"
        );
        assert_eq!(
            sound_name(SwitchKind::FenceGate(Material::Bamboo), false),
            "minecraft:block.bamboo_wood_fence_gate.close"
        );
        assert_eq!(
            sound_name(SwitchKind::Button(Material::Stone), true),
            "minecraft:block.stone_button.click_on"
        );
        assert_eq!(
            sound_name(SwitchKind::Button(Material::NetherWood), false),
            "minecraft:block.nether_wood_button.click_off"
        );
        assert_eq!(
            sound_name(SwitchKind::Lever, true),
            "minecraft:block.lever.click"
        );
    }

    #[test]
    fn sound_packet_encodes_holder_source_fixed_coords_volume_pitch_seed() {
        let packet = sound_packet(939, block_centre((0, -60, 2)), 0.3, 0.6, 42);
        assert_eq!(packet.id, clientbound::SOUND);
        let mut expected = Vec::new();
        put_varint(940, &mut expected);
        put_varint(4, &mut expected);
        expected.extend(4i32.to_be_bytes());
        expected.extend((-476i32).to_be_bytes());
        expected.extend(20i32.to_be_bytes());
        expected.extend(0.3f32.to_be_bytes());
        expected.extend(0.6f32.to_be_bytes());
        expected.extend(42i64.to_be_bytes());
        assert_eq!(packet.body, expected);
    }

    #[test]
    fn property_helpers_read_and_replace_cleanly() {
        let state =
            "minecraft:oak_door[facing=north,half=lower,hinge=left,open=false,powered=false]";
        let (base, props) = split_state(state);
        assert_eq!(base, "minecraft:oak_door");
        assert_eq!(prop(props, "open"), Some("false"));
        assert_eq!(prop(props, "half"), Some("lower"));
        assert_eq!(
            with_props(base, props, &[("open", "true")]),
            "minecraft:oak_door[facing=north,half=lower,hinge=left,open=true,powered=false]"
        );
    }
}
