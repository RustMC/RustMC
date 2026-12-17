//! Bucket interactions via Use Item: filling, emptying, waterlogging and
//! draining in Survival and Creative.
//!
//! Why: buckets target fluid sources (which have no solid block outline) as
//! well as solid block faces, so the server performs its own raycast from the
//! player's eyes along the yaw and pitch carried by Use Item.
//! Done: 3D DDA voxel raycast up to Survival (4.5) and Creative (5.0) reach;
//! filling empty buckets from water sources, lava sources and waterlogged
//! blocks; emptying water and lava buckets into air, fluids or washed-away
//! blocks (dropping loot for water) and waterlogging `waterlogged=false`
//! blocks; Survival stack splitting/replacement and Creative bucket keeping.
//! Not done: powder snow buckets, axolotl/fish/tadpole buckets, cauldrons,
//! and bucket sound packets to other nearby players.
//!
//! Sources: minecraft.wiki `Bucket`, `Attribute` (`block_interaction_range`),
//! `Player` (eye height 1.62); verified against the official 26.3 server with
//! `Use Item` packets (docs/PROVENANCE.md).

use super::{
    Dir, FluidKind, FluidState, Game, can_hold_any_fluid, fluid_state_of_name, is_air_name,
    property, split_state, with_waterlogged,
};
use crate::item::ItemStack;
use crate::server::connection::ConnectionId;
use crate::server::game::blocks::{CREATIVE_REACH, EYE_HEIGHT, SURVIVAL_REACH};
use crate::server::join::GameMode;

/// Maximum DDA voxel steps during one bucket raycast.
const MAX_RAY_STEPS: usize = 32;

impl Game {
    /// Handles `USE_ITEM` when the player holds `bucket`, `water_bucket`, or
    /// `lava_bucket`. Returns `true` if the held item was a bucket.
    pub(in crate::server::game) fn use_bucket(
        &mut self,
        id: ConnectionId,
        slot: u8,
        yaw: f32,
        pitch: f32,
    ) -> bool {
        let Some(player) = self.players.get(&id) else {
            return false;
        };
        let Some(stack) = player.inventory.get_slot(slot).cloned() else {
            return false;
        };
        let item = stack.item();
        if !matches!(
            item,
            "minecraft:bucket" | "minecraft:water_bucket" | "minecraft:lava_bucket"
        ) {
            return false;
        }
        if !matches!(player.game_mode, GameMode::Survival | GameMode::Creative) {
            return true;
        }
        let creative = player.game_mode == GameMode::Creative;
        let reach = if creative {
            CREATIVE_REACH
        } else {
            SURVIVAL_REACH
        };
        let eye = [
            player.position[0],
            player.position[1] + EYE_HEIGHT,
            player.position[2],
        ];
        let dir = look_direction(yaw, pitch);
        match item {
            "minecraft:bucket" => self.fill_bucket(id, slot, stack, creative, eye, dir, reach),
            "minecraft:water_bucket" => {
                self.empty_bucket(id, slot, creative, eye, dir, reach, FluidKind::Water)
            }
            "minecraft:lava_bucket" => {
                self.empty_bucket(id, slot, creative, eye, dir, reach, FluidKind::Lava)
            }
            _ => {}
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_bucket(
        &mut self,
        id: ConnectionId,
        slot: u8,
        stack: ItemStack,
        creative: bool,
        eye: [f64; 3],
        dir: [f64; 3],
        reach: f64,
    ) {
        let Some((hit, _face)) = self.raycast_bucket(eye, dir, reach, true) else {
            return;
        };
        let Some(name) = self.state_name_at(hit).map(str::to_owned) else {
            return;
        };
        let Some(fluid) = fluid_state_of_name(&name) else {
            return;
        };
        if !fluid.source {
            return;
        }
        let filled_item = match fluid.kind {
            FluidKind::Water => "minecraft:water_bucket",
            FluidKind::Lava => "minecraft:lava_bucket",
        };
        let replacement = if let Some(drained) = with_waterlogged(&name, false) {
            match self.source.tables.state(&drained) {
                Ok(entry) => entry.id,
                Err(_) => return,
            }
        } else {
            self.source.tables.air_state()
        };
        if !self.set_block(hit, replacement) {
            return;
        }
        let max_stack = self.items.max_stack(filled_item).unwrap_or(1);
        let Ok(filled_stack) = ItemStack::try_new(filled_item, 1, max_stack) else {
            return;
        };
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let before = player.slots();
        if creative {
            let already_has = player
                .inventory
                .all_slots()
                .any(|s| s.as_ref().is_some_and(|s| s.item() == filled_item));
            if !already_has {
                let _ = player.inventory.grant_item(filled_stack);
            }
        } else if stack.count() == 1 {
            let _ = player.inventory.set_slot(slot, Some(filled_stack));
        } else if let Ok((_, rest)) = stack.split(1) {
            let _ = player.inventory.set_slot(slot, rest);
            if player.inventory.grant_item(filled_stack.clone()).is_err() {
                player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
                self.throw(id, filled_stack);
                return;
            }
        }
        player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
    }

    #[allow(clippy::too_many_arguments)]
    fn empty_bucket(
        &mut self,
        id: ConnectionId,
        slot: u8,
        creative: bool,
        eye: [f64; 3],
        dir: [f64; 3],
        reach: f64,
        kind: FluidKind,
    ) {
        let Some((hit, face)) = self.raycast_bucket(eye, dir, reach, false) else {
            return;
        };
        let Some(hit_name) = self.state_name_at(hit).map(str::to_owned) else {
            return;
        };
        // Water bucket on a non-waterlogged waterloggable block waterlogs it directly.
        let placed = if kind == FluidKind::Water
            && property(split_state(&hit_name).1, "waterlogged") == Some("false")
            && let Some(logged_key) = with_waterlogged(&hit_name, true)
            && let Ok(logged) = self.source.tables.state(&logged_key)
        {
            self.set_block(hit, logged.id)
        } else {
            let target = face.step(hit);
            let Some(target_name) = self.state_name_at(target).map(str::to_owned) else {
                return;
            };
            if kind == FluidKind::Water
                && property(split_state(&target_name).1, "waterlogged") == Some("false")
                && let Some(logged_key) = with_waterlogged(&target_name, true)
                && let Ok(logged) = self.source.tables.state(&logged_key)
            {
                self.set_block(target, logged.id)
            } else if can_hold_any_fluid(&target_name, &self.block_tags) {
                let source = FluidState::source(kind);
                let Some(state_id) = self.state_id_for_fluid(source) else {
                    return;
                };
                let washed = !is_air_name(&target_name, &self.block_tags)
                    && !matches!(
                        split_state(&target_name).0,
                        "minecraft:water" | "minecraft:lava"
                    );
                if washed
                    && kind == FluidKind::Water
                    && let Some(old_id) = self.store.block(target.0, target.1, target.2)
                {
                    self.drop_block_loot_without_tool(target, old_id);
                }
                self.set_block(target, state_id)
            } else {
                false
            }
        };
        if !placed || creative {
            return;
        }
        let max_stack = self.items.max_stack("minecraft:bucket").unwrap_or(16);
        let Ok(empty_stack) = ItemStack::try_new("minecraft:bucket", 1, max_stack) else {
            return;
        };
        if let Some(player) = self.players.get_mut(&id) {
            let before = player.slots();
            let _ = player.inventory.set_slot(slot, Some(empty_stack));
            player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
        }
    }

    /// 3D DDA voxel raycast from `origin` along unit vector `dir` up to `reach`.
    /// When `hit_sources` is true, fluid sources stop the ray (empty bucket);
    /// otherwise fluids are skipped so the ray hits solid or waterloggable
    /// blocks behind them (filled bucket).
    fn raycast_bucket(
        &self,
        origin: [f64; 3],
        dir: [f64; 3],
        reach: f64,
        hit_sources: bool,
    ) -> Option<((i32, i32, i32), Dir)> {
        let mut x = origin[0].floor() as i32;
        let mut y = origin[1].floor() as i32;
        let mut z = origin[2].floor() as i32;
        let step_x = if dir[0] >= 0.0 { 1 } else { -1 };
        let step_y = if dir[1] >= 0.0 { 1 } else { -1 };
        let step_z = if dir[2] >= 0.0 { 1 } else { -1 };
        let next_boundary = |coord: f64, cell: i32, d: f64| -> (f64, f64) {
            if d.abs() < 1e-9 {
                (f64::INFINITY, f64::INFINITY)
            } else {
                let border = if d > 0.0 {
                    f64::from(cell + 1)
                } else {
                    f64::from(cell)
                };
                ((border - coord) / d, (1.0 / d).abs())
            }
        };
        let (mut t_max_x, t_delta_x) = next_boundary(origin[0], x, dir[0]);
        let (mut t_max_y, t_delta_y) = next_boundary(origin[1], y, dir[1]);
        let (mut t_max_z, t_delta_z) = next_boundary(origin[2], z, dir[2]);
        let mut face = Dir::Up;
        for _ in 0..MAX_RAY_STEPS {
            if let Some(name) = self.state_name_at((x, y, z)) {
                let fluid = fluid_state_of_name(name);
                let is_pure_fluid =
                    matches!(split_state(name).0, "minecraft:water" | "minecraft:lava");
                if hit_sources && fluid.is_some_and(|f| f.source) {
                    return Some(((x, y, z), face));
                }
                if !is_air_name(name, &self.block_tags) && !is_pure_fluid {
                    return Some(((x, y, z), face));
                }
            }
            let t = if t_max_x < t_max_y && t_max_x < t_max_z {
                let hit_t = t_max_x;
                t_max_x += t_delta_x;
                x += step_x;
                face = if step_x > 0 { Dir::West } else { Dir::East };
                hit_t
            } else if t_max_y < t_max_z {
                let hit_t = t_max_y;
                t_max_y += t_delta_y;
                y += step_y;
                face = if step_y > 0 { Dir::Down } else { Dir::Up };
                hit_t
            } else {
                let hit_t = t_max_z;
                t_max_z += t_delta_z;
                z += step_z;
                face = if step_z > 0 { Dir::North } else { Dir::South };
                hit_t
            };
            if t > reach {
                break;
            }
        }
        None
    }
}

fn look_direction(yaw_deg: f32, pitch_deg: f32) -> [f64; 3] {
    let yaw = f64::from(yaw_deg).to_radians();
    let pitch = f64::from(pitch_deg).to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}
