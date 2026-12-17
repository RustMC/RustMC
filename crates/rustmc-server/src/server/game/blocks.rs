//! Block play: breaking and placing, validated by the server and sent to
//! everyone who can see the change, plus the inventory state they depend on.
//!
//! Why: the server is the authority on every block; a client's action is a
//! request that is checked, applied, journaled and broadcast, or refused and
//! corrected on that client.
//! Done: creative inventory slots and the held hotbar slot; breaking
//! (instantly in creative, on finished digging in survival); placing the held
//! block item against the clicked face of an existing block into air, within
//! reach, with clear line-of-sight (no reaching through walls, #174), and not
//! inside a player; survival placement uses up the item; Block Update to every
//! player who has the chunk and Block Changed Ack to the actor.
//! Not done: dig times and tool rules (survival basics phase), placement
//! states such as stair facing (the block's default state is placed),
//! replacing grass and other replaceable blocks, and items that place a block
//! of another name.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Player Action,
//! Use Item On, Set Creative Mode Slot, Set Held Item, Block Update,
//! Acknowledge Block Change); `Attribute` (`block_interaction_range` 4.5,
//! plus 0.5 in Creative); `Player` (eye height 1.62, hitbox 0.6 × 1.8).

pub use super::reach::EYE_HEIGHT;
#[cfg(test)]
pub use super::reach::within_reach;
use super::reach::{self, ReachTarget, can_reach_block};
use super::{Game, Player};
use crate::chunk_adapter::StateKind;
use crate::discovery_java::actions::{
    PlayerActionStatus, decode_player_action, decode_use_item_on,
};
use crate::java_packets::play::clientbound;
use crate::java_wire::{pack_block_position, put_varint, read_i16_be};
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::server::world::view::chunk_of;
use crate::storage::journal::BlockEdit;
use crate::world::inventory::{CreativeChange, HOTBAR_SLOTS, OFF_HAND_SLOT};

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
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        let (slot, rest) = read_i16_be(body).map_err(|_| MALFORMED)?;
        let slot = u8::try_from(slot).map_err(|_| MALFORMED)?;
        if !rest.is_empty() || !HOTBAR_SLOTS.contains(&slot) {
            return Err(MALFORMED);
        }
        player.inventory.set_held_slot(slot).map_err(|_| MALFORMED)
    }

    /// Player Action: breaking.
    pub(super) fn player_action(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let action = decode_player_action(body).map_err(|_| MALFORMED)?;
        match action.status {
            PlayerActionStatus::DropItem => self.drop_held(id, false),
            PlayerActionStatus::DropItemStack => self.drop_held(id, true),
            PlayerActionStatus::SwapItemInHand => self.swap_hands(id),
            _ => {}
        }
        let Some(player) = self.players.get(&id) else {
            return Ok(());
        };
        let breaks = matches!(
            (player.game_mode, action.status),
            (GameMode::Creative, PlayerActionStatus::StartedDigging)
                | (GameMode::Survival, PlayerActionStatus::FinishedDigging)
        );
        if !breaks {
            // The client holds back every change it predicts until its
            // sequence is acknowledged, also when digging only starts.
            if matches!(
                action.status,
                PlayerActionStatus::StartedDigging
                    | PlayerActionStatus::StoppedDigging
                    | PlayerActionStatus::CancelledDigging
                    | PlayerActionStatus::FinishedDigging
            ) {
                player.acknowledge(action.sequence);
            }
            return Ok(());
        }
        let air = self.source.tables.air_state();
        let current = self.store.block(action.pos.0, action.pos.1, action.pos.2);
        let allowed = can_reach_block(
            player.position,
            player.sneaking,
            player.game_mode,
            ReachTarget {
                pos: action.pos,
                face: Some(u32::from(action.face)),
                cursor: None,
                strict_face: false,
            },
            |x, y, z| self.occludes_reach_at(x, y, z),
        ) && current
            .is_some_and(|state| self.source.tables.kind(state) != Some(StateKind::Air));
        let survival = player.game_mode == GameMode::Survival;
        let broken = self.resolve(id, action.pos, allowed.then_some(air), action.sequence);
        if broken
            && survival
            && let Some(state) = current
        {
            self.drop_block_loot(id, action.pos, state);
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
        let Some(target) = neighbour(action.pos, action.face) else {
            return Err(MALFORMED);
        };
        if self.try_use_block(id, &action) {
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
        let state = held
            .as_deref()
            .and_then(|item| self.source.tables.state(item).ok())
            .map(|entry| entry.id);
        // A real client only clicks an existing block.
        let clicked = self
            .store
            .block(action.pos.0, action.pos.1, action.pos.2)
            .is_some_and(|current| self.source.tables.kind(current) != Some(StateKind::Air));
        let free = self
            .store
            .block(target.0, target.1, target.2)
            .is_some_and(|current| self.source.tables.kind(current) == Some(StateKind::Air));
        let allowed = matches!(player.game_mode, GameMode::Survival | GameMode::Creative)
            && state.is_some()
            && clicked
            && free
            && can_reach_block(
                player.position,
                player.sneaking,
                player.game_mode,
                ReachTarget {
                    pos: action.pos,
                    face: Some(action.face),
                    cursor: Some([action.cursor_x, action.cursor_y, action.cursor_z]),
                    strict_face: true,
                },
                |x, y, z| self.occludes_reach_at(x, y, z),
            )
            && !self
                .players
                .values()
                .any(|other| overlaps(other.position, target));
        if self.resolve(id, target, state.filter(|_| allowed), action.sequence)
            && let Some(player) = self.players.get_mut(&id)
            && player.game_mode == GameMode::Survival
        {
            player.inventory.consume(slot, 1).map_err(|_| MALFORMED)?;
        }
        Ok(())
    }

    /// Applies `change` at `pos` (or refuses it when `None`), acknowledges
    /// `sequence` to the actor and sends the resulting state to everyone who
    /// has the chunk, the actor included, so a refused prediction is undone.
    /// Returns whether the block changed.
    fn resolve(
        &mut self,
        actor: ConnectionId,
        pos: (i32, i32, i32),
        change: Option<u32>,
        sequence: u32,
    ) -> bool {
        let changed = change.is_some_and(|state| self.set_block(pos, state));
        if let Some(player) = self.players.get(&actor) {
            player.acknowledge(sequence);
            if !changed && let Some(current) = self.store.block(pos.0, pos.1, pos.2) {
                player
                    .handle
                    .send(Outgoing::Packet(block_update(pos, current)));
            }
        }
        changed
    }

    /// Whether the loaded block at `(x, y, z)` fills the full cube and blocks
    /// reach line-of-sight.
    pub(super) fn occludes_reach_at(&self, x: i32, y: i32, z: i32) -> bool {
        let Some(state) = self.store.block(x, y, z) else {
            return false;
        };
        let Some(name) = self.source.tables.state_name(state) else {
            return self.source.tables.kind(state) != Some(StateKind::Air);
        };
        reach::occludes_reach(name)
    }

    /// Changes one block: the journal, the store and every viewer. An edit
    /// the journal does not take is refused, so nobody is shown a change
    /// that a crash would lose.
    pub(super) fn set_block(&mut self, (x, y, z): (i32, i32, i32), state: u32) -> bool {
        if self.store.block(x, y, z).is_none() {
            return false;
        }
        if let Err(error) = self.journal.append(BlockEdit { x, y, z, state }) {
            crate::server::log::event("journal_append_failed", &[("error", &error)]);
            return false;
        }
        self.store.set_block(x, y, z, state);
        let chunk = chunk_of(f64::from(x), f64::from(z));
        let update = std::sync::Arc::new(block_update((x, y, z), state));
        for player in self.players.values() {
            if player.view.has_sent(chunk) {
                player
                    .handle
                    .send(Outgoing::Shared(std::sync::Arc::clone(&update)));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
