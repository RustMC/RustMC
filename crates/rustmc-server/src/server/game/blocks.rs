//! Block play: breaking and placing, validated by the server and sent to
//! everyone who can see the change, plus the inventory state they depend on.
//!
//! Why: the server is the authority on every block; a client's action is a
//! request that is checked, applied, journaled and broadcast, or refused and
//! corrected on that client.
//! Done: creative inventory slots and the held hotbar slot; breaking
//! (instantly in creative, on finished digging in survival, removing both
//! halves of two-part blocks with one survival drop); placing the held
//! block item with vanilla single-block and two-part states (`placement`),
//! replacing `#minecraft:replaceable` blocks and merging slabs, within reach
//! (measured like the official server, see `reach`) and not inside a player;
//! survival placement uses up one item; Block Update to every player who has
//! the chunk and Block Changed Ack to the actor.
//! After every change the blocks around it are reshaped (`placement`). Like
//! the official server, there is no line-of-sight check: a modified client can
//! act through walls within reach.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Player Action,
//! Use Item On, Set Creative Mode Slot, Set Held Item, Block Update,
//! Acknowledge Block Change); `Attribute` (`block_interaction_range` 4.5,
//! plus 0.5 in Creative); `Player` (eye height 1.62, hitbox 0.6 × 1.8).

use std::collections::VecDeque;

use super::chat::system_message;
use super::chests::is_container_block;
pub use super::reach::within_reach;
use super::use_block::split_state;
use super::{Game, Player};
use crate::chunk_adapter::StateKind;
use crate::discovery_java::actions::{
    PlayerActionStatus, decode_player_action, decode_use_item_on,
};
use crate::java_packets::play::clientbound;
use crate::java_wire::{pack_block_position, put_varint, read_i16_be};
use crate::net::framing::Packet;
use crate::recipes::FurnaceKind;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::placement::{self, BlockPos, Face, PlacementRequest};
use crate::server::world::view::{chunk_of, chunk_of_block};
use crate::storage::journal::{BlockEdit, Edit};
use crate::world::inventory::{CreativeChange, HOTBAR_SLOTS, OFF_HAND_SLOT};

/// Tells a player why a block does not break. The official server reads every
/// item of its own version, so it has no message for this.
const HOLDS_UNREAD_STACKS: &str =
    "This block holds items this server version cannot read, so it cannot be broken";

/// Player hitbox width and height.
pub const PLAYER_WIDTH: f64 = 0.6;
pub const PLAYER_HEIGHT: f64 = 1.8;

/// The main hand in Use Item On; the other value is the off hand.
pub const MAIN_HAND: u32 = 0;

/// Why a block action ends the connection (malformed input only; invalid
/// but well-formed actions are refused and corrected instead).
pub const MALFORMED: &str = "Invalid packet";

/// The block next to `pos` across `face` (0 down, 1 up, 2 north, 3 south,
/// 4 west, 5 east).
#[cfg(test)]
fn neighbour((x, y, z): (i32, i32, i32), face: u32) -> Option<(i32, i32, i32)> {
    Some(match face {
        0 => (x, y - 1, z),
        1 => (x, y + 1, z),
        2 => (x, y, z - 1),
        3 => (x, y, z + 1),
        4 => (x - 1, y, z),
        5 => (x + 1, y, z),
        _ => return None,
    })
}

/// Whether a block cell overlaps a player's hitbox.
fn overlaps([px, py, pz]: [f64; 3], (x, y, z): (i32, i32, i32)) -> bool {
    let half = PLAYER_WIDTH / 2.0;
    let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
    px + half > bx
        && px - half < bx + 1.0
        && py + PLAYER_HEIGHT > by
        && py < by + 1.0
        && pz + half > bz
        && pz - half < bz + 1.0
}

fn block_update((x, y, z): (i32, i32, i32), state: u32) -> Packet {
    let mut body = pack_block_position(x, y, z).to_be_bytes().to_vec();
    put_varint(state, &mut body);
    Packet {
        id: clientbound::BLOCK_UPDATE,
        body,
    }
}

fn acknowledge(sequence: u32) -> Packet {
    let mut body = Vec::new();
    put_varint(sequence, &mut body);
    Packet {
        id: clientbound::BLOCK_CHANGED_ACK,
        body,
    }
}

impl Player {
    /// Tells the client that its action `sequence` was handled.
    pub(super) fn acknowledge(&self, sequence: u32) {
        self.handle.send(Outgoing::Packet(acknowledge(sequence)));
    }
}

impl Game {
    /// Set Creative Mode Slot; ignored outside Creative, as the client should
    /// not send it there.
    pub(super) fn creative_slot(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        if player.game_mode != GameMode::Creative {
            return Ok(());
        }
        let change = player
            .inventory
            .apply_creative_slot(body, &self.ids, &self.dynamic_ids, |item| {
                self.items.max_stack(item)
            })
            .map_err(|_| MALFORMED)?;
        match change {
            CreativeChange::Done => {}
            CreativeChange::Thrown(stack) => self.creative_throw(id, stack),
            CreativeChange::Grid(slot, stack) => self.set_grid_slot(id, slot, stack),
        }
        Ok(())
    }

    /// Set Held Item: the selected hotbar slot.
    pub(super) fn carried_item(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let (slot, rest) = read_i16_be(body).map_err(|_| MALFORMED)?;
        let slot = u8::try_from(slot).map_err(|_| MALFORMED)?;
        if !rest.is_empty() || !HOTBAR_SLOTS.contains(&slot) {
            return Err(MALFORMED);
        }
        let changed = self
            .players
            .get(&id)
            .is_some_and(|p| p.inventory.held_slot() != slot);
        if changed {
            self.cancel_dig(id);
            self.cancel_consuming(id);
        }
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        player.inventory.set_held_slot(slot).map_err(|_| MALFORMED)
    }

    /// Player Action: breaking, dropping, swapping hands.
    pub(super) fn player_action(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let action = decode_player_action(body).map_err(|_| MALFORMED)?;
        match action.status {
            PlayerActionStatus::DropItem => {
                self.cancel_dig(id);
                self.cancel_consuming(id);
                self.drop_held(id, false);
            }
            PlayerActionStatus::DropItemStack => {
                self.cancel_dig(id);
                self.cancel_consuming(id);
                self.drop_held(id, true);
            }
            PlayerActionStatus::ShootArrowOrFinishEating => {
                self.cancel_consuming(id);
            }
            PlayerActionStatus::SwapItemInHand => {
                self.cancel_dig(id);
                self.cancel_consuming(id);
                self.swap_hands(id);
            }
            PlayerActionStatus::StartedDigging
            | PlayerActionStatus::StoppedDigging
            | PlayerActionStatus::CancelledDigging
            | PlayerActionStatus::FinishedDigging => {
                self.handle_dig_action(id, &action);
            }
            _ => {}
        }
        Ok(())
    }

    /// Use Item On: using a block, or placing the held block item.
    pub(super) fn use_item_on(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let action = decode_use_item_on(body).map_err(|_| MALFORMED)?;
        let Some(face) = Face::from_protocol(action.face) else {
            return Err(MALFORMED);
        };
        if !action.is_near_block() {
            if let Some(player) = self.players.get_mut(&id) {
                player.acknowledge(action.sequence);
            }
            return Ok(());
        }
        if self.try_use_block(id, &action) {
            if let Some(hand) = super::appearance::Hand::from_protocol(action.hand) {
                self.broadcast_use_swing(id, hand);
            }
            return Ok(());
        }
        let Some(player) = self.players.get(&id) else {
            return Ok(());
        };
        let slot = match action.hand {
            MAIN_HAND => player.inventory.held_slot(),
            _ => OFF_HAND_SLOT,
        };
        let held = player
            .inventory
            .get_slot(slot)
            .map(|stack| stack.item().to_owned());
        if let Some(kind) = held
            .as_deref()
            .and_then(super::animals::AnimalKind::from_spawn_egg)
            && matches!(player.game_mode, GameMode::Survival | GameMode::Creative)
            && within_reach(
                player.position,
                player.sneaking,
                player.game_mode,
                action.pos,
            )
        {
            let survival = player.game_mode == GameMode::Survival;
            // The egg spawns in the block next to the clicked face.
            let target = face.step(action.pos);
            let spawned = self
                .spawn_animal(
                    kind,
                    [
                        f64::from(target.0) + 0.5,
                        f64::from(target.1),
                        f64::from(target.2) + 0.5,
                    ],
                    false,
                    None,
                )
                .is_some();
            if let Some(player) = self.players.get_mut(&id) {
                player.acknowledge(action.sequence);
                if spawned && survival {
                    let before = player.slots();
                    player.inventory.consume(slot, 1).map_err(|_| MALFORMED)?;
                    player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
                }
            }
            return Ok(());
        }
        if let Some(kind) = held
            .as_deref()
            .and_then(super::monsters::MonsterKind::from_spawn_egg)
            && matches!(player.game_mode, GameMode::Survival | GameMode::Creative)
            && within_reach(
                player.position,
                player.sneaking,
                player.game_mode,
                action.pos,
            )
        {
            let survival = player.game_mode == GameMode::Survival;
            // The egg spawns in the block next to the clicked face.
            let target = face.step(action.pos);
            let spawned = self
                .spawn_monster(
                    kind,
                    [
                        f64::from(target.0) + 0.5,
                        f64::from(target.1),
                        f64::from(target.2) + 0.5,
                    ],
                )
                .is_some();
            if let Some(player) = self.players.get_mut(&id) {
                player.acknowledge(action.sequence);
                if spawned && survival {
                    let before = player.slots();
                    player.inventory.consume(slot, 1).map_err(|_| MALFORMED)?;
                    player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
                }
            }
            return Ok(());
        }
        // A real client only clicks an existing block.
        let clicked = self
            .store
            .block(action.pos.0, action.pos.1, action.pos.2)
            .is_some_and(|current| self.source.tables.kind(current) != Some(StateKind::Air));
        let can_place = matches!(player.game_mode, GameMode::Survival | GameMode::Creative)
            && clicked
            && within_reach(
                player.position,
                player.sneaking,
                player.game_mode,
                action.pos,
            );
        let fallback = held.as_deref().map_or_else(
            || face.step(action.pos),
            |item| {
                let request = PlacementRequest {
                    item,
                    clicked_pos: action.pos,
                    face,
                    cursor: [action.cursor_x, action.cursor_y, action.cursor_z],
                    yaw: player.yaw,
                    pitch: player.pitch,
                    sneaking: player.sneaking,
                };
                placement::fallback_target(&request, &self.source.tables, &self.block_tags, |p| {
                    self.store.block(p.0, p.1, p.2)
                })
            },
        );
        let edits = if can_place && let Some(item) = held.as_deref() {
            let request = PlacementRequest {
                item,
                clicked_pos: action.pos,
                face,
                cursor: [action.cursor_x, action.cursor_y, action.cursor_z],
                yaw: player.yaw,
                pitch: player.pitch,
                sneaking: player.sneaking,
            };
            let air = self.source.tables.air_state();
            placement::plan(&request, &self.source.tables, &self.block_tags, |p| {
                self.store.block(p.0, p.1, p.2)
            })
            .filter(|planned| {
                !planned.is_empty()
                    && planned.iter().all(|&(pos, state)| {
                        self.store.block(pos.0, pos.1, pos.2).is_some()
                            && (state == air
                                || !self
                                    .players
                                    .values()
                                    .any(|other| overlaps(other.position, pos)))
                    })
            })
        } else {
            None
        };
        let placed = self.resolve_edits(id, fallback, edits.as_deref(), action.sequence);
        if placed {
            // Others see the placing arm swing, as on the official server.
            if let Some(hand) = super::appearance::Hand::from_protocol(action.hand) {
                self.broadcast_use_swing(id, hand);
            }
            if let Some(&(pos, _)) = edits.as_deref().and_then(<[_]>::first) {
                // Does nothing unless it is a sign.
                self.open_sign_editor(id, pos, true);
            }
        }
        if placed
            && let Some(player) = self.players.get_mut(&id)
            && player.game_mode == GameMode::Survival
        {
            player.inventory.consume(slot, 1).map_err(|_| MALFORMED)?;
        }
        Ok(())
    }

    /// Applies every edit in `changes` (or refuses when `None`), acknowledges
    /// `sequence` to the actor and sends the resulting state to everyone who
    /// has the chunk, the actor included, so a refused prediction is undone.
    /// Returns whether any block changed.
    fn resolve_edits(
        &mut self,
        actor: ConnectionId,
        fallback: BlockPos,
        changes: Option<&[(BlockPos, u32)]>,
        sequence: u32,
    ) -> bool {
        let mut changed = false;
        if let Some(edits) = changes {
            for &(pos, state) in edits {
                if self.set_block(pos, state) {
                    changed = true;
                }
            }
        }
        if let Some(player) = self.players.get(&actor) {
            player.acknowledge(sequence);
            if !changed && let Some(current) = self.store.block(fallback.0, fallback.1, fallback.2)
            {
                player
                    .handle
                    .send(Outgoing::Packet(block_update(fallback, current)));
            }
        }
        changed
    }

    /// Applies `change` at `pos` (or refuses it when `None`), acknowledges
    /// `sequence` to the actor and sends the resulting state to everyone who
    /// has the chunk, the actor included, so a refused prediction is undone.
    /// Returns whether the block changed.
    pub(super) fn resolve(
        &mut self,
        actor: ConnectionId,
        pos: (i32, i32, i32),
        change: Option<u32>,
        sequence: u32,
    ) -> bool {
        let changed = change.is_some_and(|state| self.set_block(pos, state));
        let current = self.store.block(pos.0, pos.1, pos.2);
        let kept = !changed
            && current
                .zip(change)
                .is_some_and(|(old, new)| self.destroys_unread_stacks(pos, old, new));
        if let Some(player) = self.players.get(&actor) {
            player.acknowledge(sequence);
            if kept && let Some(message) = system_message(HOLDS_UNREAD_STACKS) {
                player.handle.send(Outgoing::Packet(message));
            }
            if !changed && let Some(current) = current {
                player
                    .handle
                    .send(Outgoing::Packet(block_update(pos, current)));
            }
        }
        changed
    }

    /// Whether player `id` can reach the block at `pos`, from where they
    /// stand and whether they sneak, as the official server measures it.
    pub(super) fn player_reaches(&self, id: ConnectionId, pos: (i32, i32, i32)) -> bool {
        self.players
            .get(&id)
            .is_some_and(|p| within_reach(p.position, p.sneaking, p.game_mode, pos))
    }

    /// Whether the block at `pos` holds stacks RustMC cannot read. They
    /// cannot drop as items, so removing the block would destroy them.
    fn holds_unread_stacks(&mut self, pos: (i32, i32, i32), base: &str) -> bool {
        let chunk = chunk_of_block(pos);
        if is_container_block(base, &self.block_tags) {
            self.ensure_chunk_containers(chunk);
            let data = self.containers.blocks.get(&pos);
            data.is_some_and(|data| !data.kept.is_empty())
        } else if FurnaceKind::from_block(base).is_some() {
            self.ensure_chunk_furnaces(chunk);
            let data = self.furnaces.blocks.get(&pos);
            data.is_some_and(|data| !data.kept.is_empty())
        } else {
            false
        }
    }

    /// Whether changing the block at `pos` from `old` to `new` would destroy
    /// stacks RustMC cannot read.
    fn destroys_unread_stacks(&mut self, pos: (i32, i32, i32), old: u32, new: u32) -> bool {
        let tables = &self.source.tables;
        let base = |state| tables.state_name(state).map(|name| split_state(name).0);
        let (Some(old_base), new_base) = (base(old), base(new)) else {
            return false;
        };
        // A copper chest that joins another may change its name.
        let is_chest = |base| placement::is_chest_block(base, &self.block_tags);
        if new_base == Some(old_base) || (is_chest(old_base) && new_base.is_some_and(is_chest)) {
            return false;
        }
        let old_base = old_base.to_owned();
        self.holds_unread_stacks(pos, &old_base)
    }

    /// Gives the fences, walls, panes, gates and stairs around a changed block
    /// the shape that fits it now.
    pub(super) fn reshape_neighbours(&mut self, pos: (i32, i32, i32)) {
        // The changes made here reshape nothing more: the list is complete.
        if self.reshaping {
            return;
        }
        let shaped =
            placement::neighbour_updates(&[pos], &self.source.tables, &self.block_tags, |at| {
                self.store.block(at.0, at.1, at.2)
            });
        self.reshaping = true;
        for ((x, y, z), state) in shaped {
            // Beside a chunk that is not loaded the shape is not known.
            let known = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .all(|(dx, dz)| self.store.block(x + dx, y, z + dz).is_some());
            if known {
                self.set_block((x, y, z), state);
            }
        }
        self.reshaping = false;
    }

    /// Takes away the blocks around `pos` that lost what held them, dropping
    /// their items, and then what those held. Each removal is a change that
    /// comes back here, where it only joins the list: a player decides how
    /// long a chain is, so it must not grow the stack.
    pub(super) fn drop_unsupported(&mut self, pos: (i32, i32, i32)) {
        if let Some(waiting) = &mut self.support_checks {
            waiting.push_back(pos);
            return;
        }
        self.support_checks = Some(VecDeque::from([pos]));
        while let Some(next) = self.support_checks.as_mut().and_then(VecDeque::pop_front) {
            self.drop_unsupported_around(next);
        }
        self.support_checks = None;
    }

    fn drop_unsupported_around(&mut self, (x, y, z): (i32, i32, i32)) {
        const AROUND: [(i32, i32, i32); 6] = [
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, -1),
            (0, 0, 1),
            (-1, 0, 0),
            (1, 0, 0),
        ];
        for (dx, dy, dz) in AROUND {
            let at = (x + dx, y + dy, z + dz);
            let Some(state) = self.store.block(at.0, at.1, at.2) else {
                continue;
            };
            let tables = &self.source.tables;
            let block_at = |p: (i32, i32, i32)| self.store.block(p.0, p.1, p.2);
            let falls = tables.state_name(state).is_some_and(|key| {
                !placement::support::stays(key, at, tables, &self.block_tags, &block_at)
            });
            if !falls {
                continue;
            }
            let left = placement::clear_state_for(at, tables, block_at);
            if self.set_block(at, left) {
                self.drop_loot_of_fallen_block(at, state);
            }
        }
    }

    /// Changes one block: the journal, the store and every viewer. An edit
    /// the journal does not take is refused, so nobody is shown a change
    /// that a crash would lose, and so is one that would destroy stacks
    /// RustMC cannot read.
    pub(super) fn set_block(&mut self, (x, y, z): (i32, i32, i32), state: u32) -> bool {
        let Some(current) = self.store.block(x, y, z) else {
            return false;
        };
        if self.destroys_unread_stacks((x, y, z), current, state) {
            crate::server::log::event(
                "block_kept",
                &[
                    ("x", &x),
                    ("y", &y),
                    ("z", &z),
                    ("reason", &"it holds items this version cannot read"),
                ],
            );
            return false;
        }
        if let Err(error) = self
            .journal
            .append(&Edit::Block(BlockEdit { x, y, z, state }))
        {
            crate::server::log::event("journal_append_failed", &[("error", &error)]);
            return false;
        }
        let previous = self.store.set_block(x, y, z, state);
        let chunk = chunk_of(f64::from(x), f64::from(z));
        let update = std::sync::Arc::new(block_update((x, y, z), state));
        for player in self.players.values() {
            if player.view.has_sent(chunk) {
                player
                    .handle
                    .send(Outgoing::Shared(std::sync::Arc::clone(&update)));
            }
        }
        self.sign_block_changed((x, y, z), current, state);
        self.chest_block_changed((x, y, z), current, state);
        self.on_block_changed((x, y, z), previous, state);
        true
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_support;
