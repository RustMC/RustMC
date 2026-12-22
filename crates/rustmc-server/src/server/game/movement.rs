//! Player movement: accepting the client's reported position and rotation,
//! within bounds the server enforces.
//!
//! Why: the client simulates its own movement, so the server must refuse
//! positions that are impossible or that would skip across the world.
//! Done: kicks for non-finite or out-of-world coordinates, for more than one
//! move in a tick and for hovering; moves that are too far (`pace`) or go
//! through blocks (`walls`) are undone with a teleport back; moves sent before
//! the client confirmed a teleport are ignored; the view follows the player.
//! TODO: what `pace` and `walls` name; players who stand on boats or other
//! entities, once there are any.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Set Player
//! Position, Set Player Position and Rotation, Set Player Rotation,
//! Synchronize Player Position, Confirm Teleportation); `World border`
//! (the world ends 30 million blocks from the origin); the limits as measured in
//! docs/provenance/movement-checks.md.

pub(super) mod pace;
pub(super) mod room;
mod walls;

pub(super) use walls::{STEP, Shapes as WallShapes};

use super::explosion::shapes::Cuboid;
use super::fluids::FluidKind;
use super::harm::{Body, body_that_fits, fluid_in};
use super::{Game, reason};
use crate::chunk_adapter::registry::RegistryTables;
use crate::java_packets::play::serverbound;
use crate::protocol::movement::{ServerboundMovementPacket, decode_serverbound_movement_packet};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::{GameMode, ability, teleport};
use crate::server::world::store::ChunkStore;
use crate::server::world::view::chunk_of;
use crate::vanilla::feature::BlockTags;

/// Largest horizontal coordinate a player may report: the world border's
/// maximum distance from the origin.
pub const MAX_HORIZONTAL: f64 = 30_000_000.0;
/// Largest vertical distance from y = 0 a player may report; RustMC policy,
/// far outside any reachable height.
pub const MAX_VERTICAL: f64 = 20_000_000.0;
/// Why a move ends the connection.
pub const INVALID_MOVE: &str = "Invalid move player packet received";
/// Why a player who stays in the air is disconnected.
const HOVERING: &str = "multiplayer.disconnect.flying";

pub(super) fn in_world([x, y, z]: [f64; 3]) -> bool {
    [x, y, z].iter().all(|v| v.is_finite())
        && x.abs() <= MAX_HORIZONTAL
        && z.abs() <= MAX_HORIZONTAL
        && y.abs() <= MAX_VERTICAL
}

/// The blocks of the world as walls see them.
pub(super) struct WorldBlocks<'a> {
    pub store: &'a ChunkStore,
    pub tables: &'a RegistryTables,
    pub tags: &'a BlockTags,
    pub shapes: &'a mut WallShapes,
}

impl room::Blocks for WorldBlocks<'_> {
    fn each_box(&mut self, [x, y, z]: [i32; 3], take: &mut dyn FnMut(&Cuboid)) {
        if let Some(id) = self.store.block(x, y, z)
            && let Some(state) = self.tables.state_name(id)
        {
            self.shapes.of(id, state, self.tags).iter().for_each(take);
        }
    }
}

impl Game {
    /// Handles the four serverbound movement packets.
    pub(super) fn move_player(
        &mut self,
        id: ConnectionId,
        packet_id: u32,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        let changes_place = matches!(
            packet_id,
            serverbound::MOVE_PLAYER_POS | serverbound::MOVE_PLAYER_POS_ROT
        );
        let (position, rotation, on_ground) =
            match decode_serverbound_movement_packet(packet_id, body) {
                Ok(ServerboundMovementPacket::Pos(p)) => ([p.x, p.y, p.z], None, p.on_ground),
                Ok(ServerboundMovementPacket::PosRot(p)) => {
                    ([p.x, p.y, p.z], Some((p.yaw, p.pitch)), p.on_ground)
                }
                Ok(ServerboundMovementPacket::Rot(p)) => {
                    (player.position, Some((p.yaw, p.pitch)), p.on_ground)
                }
                // Only the ground changed: a landing on the very spot where
                // the last packet was sent.
                Ok(ServerboundMovementPacket::Status(p)) => (player.position, None, p.on_ground),
                _ => return Err(reason::BAD_PACKET),
            };
        let rotation_ok = rotation.is_none_or(|(yaw, pitch)| yaw.is_finite() && pitch.is_finite());
        if !in_world(position) || !rotation_ok {
            return Err(INVALID_MOVE);
        }
        if player.awaiting_teleport.is_some() {
            // Moves sent before the client confirmed the last teleport are
            // stale; vanilla ignores them the same way.
            return Ok(());
        }
        if changes_place && !player.pace.takes_move() {
            return Err(INVALID_MOVE);
        }
        if player.pace.is_too_far(position) || self.is_walled_off(id, position) {
            return self.undo_move(id);
        }
        let near = self.is_near_block(id, position);
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        player
            .pace
            .note_height(position[1] - player.position[1], near);
        let prev_position = player.position;
        let prev_on_ground = player.on_ground;
        player.position = position;
        player.on_ground = on_ground;
        player.moved = true;
        if let Some((yaw, pitch)) = rotation {
            player.yaw = yaw;
            player.pitch = pitch;
        }
        for out in player.view.recenter(chunk_of(position[0], position[2])) {
            if !player.handle.send(out) {
                return Err(reason::SLOW);
            }
        }
        self.after_move(id, prev_position, on_ground);
        self.after_move_hunger(id, prev_position, position, prev_on_ground, on_ground);
        Ok(())
    }

    /// Puts a player back where they were before a move that is not allowed.
    fn undo_move(&mut self, id: ConnectionId) -> Result<(), &'static str> {
        let Some(player) = self.players.get_mut(&id) else {
            return Ok(());
        };
        player.next_teleport_id = player.next_teleport_id.wrapping_add(1);
        let teleport_id = player.next_teleport_id;
        player.awaiting_teleport = Some(teleport_id);
        let back = teleport(teleport_id, player.position, player.yaw, player.pitch);
        if player.handle.send(Outgoing::Packet(back)) {
            Ok(())
        } else {
            Err(reason::SLOW)
        }
    }

    /// The name of the block state at a place; `None` where nothing is loaded.
    fn state_around(&self, x: i32, y: i32, z: i32) -> Option<&str> {
        match self.store.block(x, y, z) {
            Some(state) => self.source.tables.state_name(state),
            // Above and below the world there is only air.
            None => {
                let chunk = (x.div_euclid(16), z.div_euclid(16));
                self.store.is_loaded(chunk).then_some("minecraft:air")
            }
        }
    }

    /// Whether blocks forbid the player's move to `to`.
    fn is_walled_off(&mut self, id: ConnectionId, to: [f64; 3]) -> bool {
        let Some(player) = self.players.get(&id) else {
            return false;
        };
        let from = player.position;
        if from == to || player.game_mode == GameMode::Spectator {
            return false;
        }
        let state_at = |x, y, z| self.state_around(x, y, z);
        let wet = |[x, y, z]: [f64; 3]| {
            let state = state_at(x.floor() as i32, y.floor() as i32, z.floor() as i32);
            matches!(state.and_then(fluid_in), Some((FluidKind::Water, _)))
        };
        // The client may change its body a tick before or after the server, so
        // the smaller one counts; in water it may be swimming.
        let height = if wet(from) || wet(to) {
            Body::Crawling.height()
        } else {
            let now = body_that_fits(from, player.sneaking, &self.block_tags, state_at);
            let last = player.health.body.height();
            now.map_or(last, |body| body.height().min(last))
        };
        let crosses = player.game_mode == GameMode::Creative;
        let mut blocks = WorldBlocks {
            store: &self.store,
            tables: &self.source.tables,
            tags: &self.block_tags,
            shapes: &mut self.wall_shapes,
        };
        walls::is_blocked(from, to, height, crosses, &mut blocks)
    }

    fn is_near_block(&self, id: ConnectionId, position: [f64; 3]) -> bool {
        self.players.get(&id).is_none_or(|player| {
            let height = player.health.body.height();
            walls::is_near_block(position, height, |x, y, z| self.state_around(x, y, z))
        })
    }

    /// Starts a new tick for everybody's moves and disconnects who hovered for
    /// too long.
    pub(super) fn tick_pace(&mut self) {
        let mut hovering = Vec::new();
        for (id, player) in &mut self.players {
            let may_fly = player.game_mode.ability_flags() & ability::ALLOW_FLYING != 0;
            let exempt = may_fly || player.health.dead;
            if player.pace.server_tick(player.position, exempt) {
                hovering.push(*id);
            }
        }
        for id in hovering {
            self.remove_player_translated(id, HOVERING);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_world_ends_at_the_border_and_at_finite_numbers() {
        assert!(in_world([0.5, 64.0, 0.5]));
        assert!(in_world([MAX_HORIZONTAL, -64.0, -MAX_HORIZONTAL]));
        assert!(!in_world([MAX_HORIZONTAL + 1.0, 64.0, 0.0]));
        assert!(!in_world([0.0, MAX_VERTICAL * 2.0, 0.0]));
        assert!(!in_world([f64::NAN, 64.0, 0.0]));
        assert!(!in_world([0.0, f64::INFINITY, 0.0]));
    }
}
