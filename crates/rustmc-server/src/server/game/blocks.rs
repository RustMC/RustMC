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
//! and not inside a player; survival placement uses up one item; Block Update
//! to every player who has the chunk and Block Changed Ack to the actor.
//! Not done: dig times and tool rules (survival basics phase), neighbour
//! connections (`placement`), and a check that
//! nothing stands between the player and the block: a modified client can act
//! through walls within reach.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Player Action,
//! Use Item On, Set Creative Mode Slot, Set Held Item, Block Update,
//! Acknowledge Block Change); `Attribute` (`block_interaction_range` 4.5,
//! plus 0.5 in Creative); `Player` (eye height 1.62, hitbox 0.6 × 1.8).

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
use crate::server::placement::{self, BlockPos, Face, PlacementRequest};
use crate::server::world::view::chunk_of;
use crate::storage::journal::BlockEdit;
use crate::world::inventory::{CreativeChange, HOTBAR_SLOTS, OFF_HAND_SLOT};

/// Eye height of a standing player.
pub const EYE_HEIGHT: f64 = 1.62;
/// Default `block_interaction_range` attribute.
pub const SURVIVAL_REACH: f64 = 4.5;
/// Creative mode adds 0.5 to the interaction range.
pub const CREATIVE_REACH: f64 = 5.0;
/// Extra distance allowed for the player moving between the click and the
/// server applying it; a RustMC choice, not a vanilla value.
pub const REACH_ALLOWANCE: f64 = 1.0;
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

pub(super) fn within_reach(
    position: [f64; 3],
    game_mode: GameMode,
    (x, y, z): (i32, i32, i32),
) -> bool {
    let reach = match game_mode {
        GameMode::Creative => CREATIVE_REACH,
        _ => SURVIVAL_REACH,
    } + REACH_ALLOWANCE;
    let eye = [position[0], position[1] + EYE_HEIGHT, position[2]];
    let centre = [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5];
    let distance_sq: f64 = eye.iter().zip(centre).map(|(a, b)| (a - b) * (a - b)).sum();
    distance_sq <= reach * reach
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
        let allowed = within_reach(player.position, player.game_mode, action.pos)
            && current.is_some_and(|state| self.source.tables.kind(state) != Some(StateKind::Air));
        let survival = player.game_mode == GameMode::Survival;
        let partner = if allowed && let Some(state) = current {
            placement::break_partner(action.pos, state, &self.source.tables, |p| {
                self.store.block(p.0, p.1, p.2)
            })
        } else {
            None
        };
        let broken = self.resolve(id, action.pos, allowed.then_some(air), action.sequence);
        if broken && let Some(state) = current {
            self.on_block_broken_window(action.pos, state);
            if survival {
                let (loot_pos, loot_state) =
                    placement::loot_source(action.pos, state, partner, &self.source.tables);
                self.drop_block_loot(id, loot_pos, loot_state);
            }
            if let Some((partner_pos, _)) = partner {
                let clear = placement::clear_state_for(partner_pos, &self.source.tables, |p| {
                    self.store.block(p.0, p.1, p.2)
                });
                self.set_block(partner_pos, clear);
            }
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
        if self.try_use_block(id, &action) {
            self.broadcast_swing(id, action.hand as u8);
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
            && within_reach(player.position, player.game_mode, action.pos)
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
            && within_reach(player.position, player.game_mode, action.pos)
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
            && within_reach(player.position, player.game_mode, action.pos);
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
            self.broadcast_swing(id, action.hand as u8);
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
        self.on_block_changed((x, y, z), previous, state);
        true
    }
}

#[cfg(test)]
mod tests;
