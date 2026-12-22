//! Signs: opening the editor, writing, dyes, ink and wax.
//!
//! Why: players write on signs, and what they send is text for everyone, so
//! the server decides who may write on which sign and what is left of it.
//! Done: the editor for a placed and for a used sign, on the side the player
//! stands at; one writer at a time, until they write, go away or die; removal
//! of formatting codes; dyes, glow ink, ink sacs and honeycomb; text for
//! players who are there and, through the chunk packet, for those who come
//! later.
//! TODO: commands in the text of a sign that run when it is used, and
//! attributes that change how far a player reaches (#227).
//!
//! Sources: every rule here was measured on the official 26.3 server
//! (docs/provenance/blocks.md).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::Game;
use super::blocks::MAIN_HAND;
use super::reason;
use super::use_block::{prop, split_state};
use super::windows::can_stay_open;
use crate::discovery_java::actions::UseItemOn;
use crate::java_packets::play::clientbound;
use crate::java_wire::{
    pack_block_position, put_varint, read_i64_be, read_string, unpack_block_position,
};
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of_block;
use crate::storage::nbt::write_network;
use crate::storage::signs::{LINES, Sign, SignKind, SignSide, dye_color};
use crate::world::inventory::OFF_HAND_SLOT;

type BlockPos = (i32, i32, i32);

/// The longest line a client may send, in UTF-16 units as Java counts them.
const MAX_LINE_UNITS: usize = 384;
/// Bytes a UTF-16 unit takes in UTF-8 at most.
const MAX_UNIT_BYTES: usize = 3;
/// Starts a formatting code such as `§c`, which players may not use.
const FORMATTING: char = '§';
/// Level event for the particles of waxing.
const WAX_ON_EVENT: i32 = 3003;
const SIGN_VOLUME: f32 = 1.0;
const SIGN_PITCH: f32 = 1.0;
/// Where the plate of a sign on a wall is, from the middle of its block
/// towards the wall.
const WALL_SIGN_DEPTH: f64 = 7.0 / 16.0;
/// Turn between two values of `rotation`, in degrees.
const ROTATION_STEP: f64 = 22.5;

/// Who is writing on which sign.
#[derive(Debug, Default)]
pub(super) struct SignWriters(BTreeMap<BlockPos, ConnectionId>);

/// Whether a player at `feet` looks at the front of the sign `base` with
/// `props` at `pos`.
fn stands_in_front(base: &str, props: &str, pos: BlockPos, feet: [f64; 3]) -> bool {
    let (front, depth) = match prop(props, "facing") {
        Some(facing) => {
            let front = match facing {
                "south" => [0.0, 1.0],
                "west" => [-1.0, 0.0],
                "east" => [1.0, 0.0],
                _ => [0.0, -1.0],
            };
            let hangs = base.ends_with("_hanging_sign");
            (front, if hangs { 0.0 } else { WALL_SIGN_DEPTH })
        }
        None => {
            let turn = prop(props, "rotation").and_then(|turn| turn.parse::<f64>().ok());
            let yaw = (turn.unwrap_or(0.0) * ROTATION_STEP).to_radians();
            ([-yaw.sin(), yaw.cos()], 0.0)
        }
    };
    let from = |block: i32, feet: f64, front: f64| {
        (feet - (f64::from(block) + 0.5 - front * depth)) * front
    };
    from(pos.0, feet[0], front[0]) + from(pos.2, feet[2], front[1]) >= 0.0
}

/// Whether another hanging sign goes next to this one when `face` is used,
/// instead of the editor opening.
fn takes_hanging_sign(props: &str, face: u32) -> bool {
    // Faces in protocol order: down, up, north, south, west, east.
    match prop(props, "facing") {
        Some("north" | "south") => !matches!(face, 2 | 3),
        Some(_) => !matches!(face, 4 | 5),
        None => face == 0,
    }
}

/// A line without formatting codes.
fn plain(line: &str) -> String {
    let mut kept = String::with_capacity(line.len());
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        let is_code = |next: &char| matches!(next.to_ascii_lowercase(), '0'..='9' | 'a'..='f' | 'k'..='o' | 'r');
        if c == FORMATTING && rest.next_if(is_code).is_some() {
            continue;
        }
        kept.push(c);
    }
    kept
}

/// `Update Sign`: the sign, whether its front was written on, and the lines.
struct SignUpdate {
    pos: BlockPos,
    lines: [String; LINES],
    front: bool,
}

impl SignUpdate {
    fn decode(body: &[u8]) -> Option<Self> {
        let (pos, mut body) = read_i64_be(body).ok()?;
        let mut lines: [String; LINES] = Default::default();
        for line in &mut lines {
            let (text, rest) = read_string(body, MAX_LINE_UNITS * MAX_UNIT_BYTES).ok()?;
            if text.encode_utf16().count() > MAX_LINE_UNITS {
                return None;
            }
            *line = plain(text);
            body = rest;
        }
        let [front @ (0 | 1)] = body else {
            return None;
        };
        Some(Self {
            pos: unpack_block_position(pos),
            lines,
            front: *front == 1,
        })
    }
}

/// `Open Sign Editor`.
fn open_editor_packet((x, y, z): BlockPos, front: bool) -> Packet {
    let mut body = pack_block_position(x, y, z).to_be_bytes().to_vec();
    body.push(u8::from(front));
    Packet {
        id: clientbound::OPEN_SIGN_EDITOR,
        body,
    }
}

/// What using `item` does to a sign, if anything.
enum Change {
    Wax,
    Color(&'static str),
    Glow(bool),
}

impl Change {
    fn by(item: &str) -> Option<Self> {
        match item {
            "minecraft:honeycomb" => Some(Self::Wax),
            "minecraft:glow_ink_sac" => Some(Self::Glow(true)),
            "minecraft:ink_sac" => Some(Self::Glow(false)),
            _ => dye_color(item).map(Self::Color),
        }
    }

    /// Whether it makes a difference on this side.
    fn alters(&self, side: &SignSide) -> bool {
        match self {
            Self::Wax => true,
            Self::Color(color) => side.has_text() && side.color != *color,
            Self::Glow(glow) => side.has_text() && side.glowing != *glow,
        }
    }

    const fn sound(&self) -> &'static str {
        match self {
            Self::Wax => "minecraft:item.honeycomb.wax_on",
            Self::Color(_) => "minecraft:item.dye.use",
            Self::Glow(true) => "minecraft:item.glow_ink_sac.use",
            Self::Glow(false) => "minecraft:item.ink_sac.use",
        }
    }
}

impl Game {
    /// The kind of sign at `pos`, if there is one.
    fn sign_kind(&self, pos: BlockPos) -> Option<SignKind> {
        let state = self.store.block(pos.0, pos.1, pos.2)?;
        let name = self.source.tables.state_name(state)?;
        SignKind::of_block(split_state(name).0)
    }

    /// Keeps the text of the sign at `pos` in step with its block, which was
    /// just set to `state` from `previous`.
    pub(super) fn sign_block_changed(&mut self, pos: BlockPos, previous: u32, state: u32) {
        let tables = &self.source.tables;
        let base = |state| tables.state_name(state).map(|name| split_state(name).0);
        let (old, new) = (base(previous), base(state));
        if old == new {
            return;
        }
        let kind = new.and_then(SignKind::of_block);
        if kind.is_none() && old.and_then(SignKind::of_block).is_none() {
            return;
        }
        self.sign_writers.0.remove(&pos);
        match kind {
            Some(kind) => self.change_sign(pos, Sign::blank(kind)),
            None => self.store.set_sign(pos, None),
        }
    }

    /// Stores what a sign says now and tells everyone who has its chunk.
    fn change_sign(&mut self, pos: BlockPos, sign: Sign) {
        let id = self.ids.block_entity_type_id(sign.kind.entity_id());
        if let Some(id) = id {
            let mut body = pack_block_position(pos.0, pos.1, pos.2)
                .to_be_bytes()
                .to_vec();
            put_varint(id, &mut body);
            write_network(&sign.client_tag(), &mut body);
            let packet = Arc::new(Packet {
                id: clientbound::BLOCK_ENTITY_DATA,
                body,
            });
            let chunk = chunk_of_block(pos);
            for player in self.players.values() {
                if player.view.has_sent(chunk) {
                    player.handle.send(Outgoing::Shared(Arc::clone(&packet)));
                }
            }
        }
        self.store.set_sign(pos, Some(sign));
        self.note_sign_change(pos);
    }

    /// Brings back what a journal record says is written on a sign, if the
    /// sign is still there.
    pub(super) fn replay_sign(&mut self, pos: BlockPos, sign: Sign) {
        if self.sign_kind(pos) != Some(sign.kind) {
            return;
        }
        self.store.set_sign(pos, Some(sign));
        // Compaction keeps only the newest record of a place, so what says
        // that a chest was there and is gone may have made room for this one.
        let chunk = chunk_of_block(pos);
        if self.store.is_journal_only(chunk) {
            return;
        }
        self.ensure_chunk_containers(chunk);
        self.containers.blocks.remove(&pos);
        self.ensure_chunk_furnaces(chunk);
        self.furnaces.blocks.remove(&pos);
    }

    /// Drops the text of a sign whose block a replayed edit took away.
    pub(super) fn forget_lost_sign(&mut self, pos: BlockPos) {
        let text = self.store.sign(pos).map(|sign| sign.kind);
        if text.is_some() && text != self.sign_kind(pos) {
            self.store.set_sign(pos, None);
        }
    }

    /// Lets a player write on a side of the sign at `pos`.
    pub(super) fn open_sign_editor(&mut self, id: ConnectionId, pos: BlockPos, front: bool) {
        if self.sign_kind(pos).is_none() {
            return;
        }
        if let Some(player) = self.players.get(&id) {
            self.sign_writers.0.insert(pos, id);
            let packet = open_editor_packet(pos, front);
            player.handle.send(Outgoing::Packet(packet));
        }
    }

    /// Uses the sign that was clicked. Returns `true` when it was one and the
    /// click is answered, so that no block is placed.
    pub(super) fn try_use_sign(
        &mut self,
        id: ConnectionId,
        action: &UseItemOn,
        base: &str,
        props: &str,
    ) -> bool {
        let (Some(kind), Some(player)) = (SignKind::of_block(base), self.players.get(&id)) else {
            return false;
        };
        if !matches!(player.game_mode, GameMode::Survival | GameMode::Creative) {
            return false;
        }
        let slot = match action.hand {
            MAIN_HAND => player.inventory.held_slot(),
            _ => OFF_HAND_SLOT,
        };
        let held = player.inventory.get_slot(slot);
        let item = held.map(|stack| stack.item().to_owned());
        let hangs = |item: &String| item.ends_with("_hanging_sign");
        if kind == SignKind::HangingSign
            && item.as_ref().is_some_and(hangs)
            && takes_hanging_sign(props, action.face)
        {
            return false;
        }
        let survival = player.game_mode == GameMode::Survival;
        let front = stands_in_front(base, props, action.pos, player.position);
        player.acknowledge(action.sequence);
        let pos = action.pos;
        let known = self.store.sign(pos).cloned();
        let mut sign = known.unwrap_or_else(|| Sign::blank(kind));
        if sign.waxed {
            let sound = "minecraft:block.sign.waxed_interact_fail";
            self.play_block_sound(sound, pos, SIGN_VOLUME, SIGN_PITCH, None);
            return true;
        }
        if self.sign_writers.0.get(&pos).is_some_and(|by| *by != id) {
            return true;
        }
        let side = sign.side_mut(front);
        let change = item.as_deref().and_then(Change::by);
        let Some(change) = change.filter(|change| change.alters(side)) else {
            self.open_sign_editor(id, pos, front);
            return true;
        };
        match change {
            Change::Wax => sign.waxed = true,
            Change::Color(color) => side.color = color,
            Change::Glow(glow) => side.glowing = glow,
        }
        if matches!(change, Change::Wax) {
            self.broadcast_level_event(WAX_ON_EVENT, pos, 0, false);
        }
        self.play_block_sound(change.sound(), pos, SIGN_VOLUME, SIGN_PITCH, None);
        self.change_sign(pos, sign);
        if survival && let Some(player) = self.players.get_mut(&id) {
            let before = player.slots();
            // The slot held the item a moment ago.
            let _ = player.inventory.consume(slot, 1);
            player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
        }
        true
    }

    /// Serverbound `Update Sign`: what a player wrote. Only the player the
    /// editor was opened for may write, and only once.
    pub(super) fn sign_update(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let update = SignUpdate::decode(body).ok_or(reason::BAD_PACKET)?;
        let pos = update.pos;
        if self.sign_writers.0.get(&pos) != Some(&id) || !self.may_write(id, pos) {
            return Ok(());
        }
        self.sign_writers.0.remove(&pos);
        let Some(kind) = self.sign_kind(pos) else {
            return Ok(());
        };
        let known = self.store.sign(pos).cloned();
        let mut sign = known.unwrap_or_else(|| Sign::blank(kind));
        if !sign.waxed {
            sign.side_mut(update.front).write(update.lines);
            self.change_sign(pos, sign);
        }
        Ok(())
    }

    /// Whether a player who opened the editor may still write.
    fn may_write(&self, id: ConnectionId, pos: BlockPos) -> bool {
        self.players.get(&id).is_some_and(|player| {
            !player.health.dead
                && can_stay_open(player.position, player.sneaking, player.game_mode, pos)
        })
    }

    /// Frees the signs whose writer died, left or went too far away.
    pub(super) fn tick_sign_writers(&mut self) {
        let mut writers = std::mem::take(&mut self.sign_writers);
        writers.0.retain(|pos, id| self.may_write(*id, *pos));
        self.sign_writers = writers;
    }
}

#[cfg(test)]
mod tests;
