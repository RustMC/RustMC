//! Freezing in powder snow: frost on the screen, slower steps and damage.
//!
//! Why: the client starts the frost by itself in powder snow, so without the
//! server's count it never goes away, and the cold is no danger.
//!
//! Measured tick by tick on the official Java 26.3 server
//! (docs/provenance/harmful-blocks.md):
//! - In powder snow the count rises by 1 per tick up to 140; outside it falls
//!   by 2 per tick. Touching the snow with any part of the body is enough.
//! - At 140 the player takes 1 damage every 40 ticks, whatever their armor.
//! - One piece of leather armor stops the count from rising. Creative players
//!   freeze as well, without damage; spectators do not.
//! - Fire and lava take the count back to 0 at once. A burning player melts
//!   the snow they touch, and the snow puts them out.
//! - While the count is above 0 and there is a block below the feet, walking
//!   is slower by `0.05 * count / 140`.
//!
//! Done: everything above; animals and monsters freeze by the same count.
//! TODO: mobs that never freeze or are hurt more, once there are any.
//!
//! Sources: measurements on the official Java 26.3 server; its item tag
//! `freeze_immune_wearables` (leather armor).

use super::super::Player;
use super::{Exposure, Hazard, Surroundings};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::{put_string, put_varint};
use crate::net::framing::Packet;
use crate::protocol::ids::ProtocolIds;
use crate::storage::players::FULLY_FROZEN;
use crate::world::inventory::{CHEST_SLOT, FEET_SLOT, HEAD_SLOT, LEGS_SLOT, PlayerInventory};

/// How much of the frost goes away per tick out of the snow.
const THAW: i32 = 2;
/// Ticks between two hits of a player who is frozen through.
const FREEZE_INTERVAL: u64 = 40;
const FREEZE_DAMAGE: f32 = 1.0;

const MOVEMENT_SPEED: &str = "minecraft:movement_speed";
/// What a player walks at, a 32-bit number sent as a 64-bit one.
const WALKING_SPEED: f32 = 0.1;
/// How much slower a player who is frozen through walks.
const FROZEN_SLOWDOWN: f32 = -0.05;
/// How much faster a sprinting player is, as a share of the speed.
const SPRINT_BONUS: f32 = 0.3;
/// Attribute modifier operations: add the amount, or multiply the total.
const ADD: u32 = 0;
const MULTIPLY_TOTAL: u32 = 2;

/// Whether a player wears something that keeps the cold away.
pub(super) fn is_dressed_warm(inventory: &PlayerInventory) -> bool {
    [HEAD_SLOT, CHEST_SLOT, LEGS_SLOT, FEET_SLOT]
        .into_iter()
        .filter_map(|slot| inventory.get_slot(slot))
        .map(ItemStack::item)
        .any(|item| {
            matches!(
                item,
                "minecraft:leather_helmet"
                    | "minecraft:leather_chestplate"
                    | "minecraft:leather_leggings"
                    | "minecraft:leather_boots"
            )
        })
}

impl Exposure {
    /// Moves the frost on by one tick; the hit of one who is frozen through,
    /// if it is due on this `tick`. The cold cannot get at a `warm` one.
    pub fn tick_freezing(
        &mut self,
        at: &Surroundings,
        warm: bool,
        tick: u64,
    ) -> Option<(f32, Hazard)> {
        self.frozen = if at.in_lava || at.fire.is_some() {
            0
        } else if at.powder_snow.is_some() && !warm {
            (self.frozen + 1).min(FULLY_FROZEN)
        } else {
            (self.frozen - THAW).max(0)
        };
        (self.frozen == FULLY_FROZEN && tick.is_multiple_of(FREEZE_INTERVAL))
            .then_some((FREEZE_DAMAGE, Hazard::Freeze))
    }
}

/// What makes a player walk slower or faster than usual.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WalkingSpeed {
    /// How frozen the player is, or 0 where that does not slow them down.
    frozen: i32,
    sprinting: bool,
}

impl WalkingSpeed {
    pub fn of(player: &Player, over_block: bool) -> Self {
        Self {
            frozen: if over_block {
                player.health.exposure.frozen
            } else {
                0
            },
            sprinting: player.sprinting,
        }
    }

    /// `Update Attributes` with the walking speed. It replaces everything the
    /// client knows about that speed, so sprinting has to be in it as well.
    /// `None` where the game's data has no such attribute.
    pub fn packet(self, entity_id: i32, ids: &ProtocolIds) -> Option<Packet> {
        Some(self.speed_packet(entity_id, ids.attribute_id(MOVEMENT_SPEED)?))
    }

    fn speed_packet(self, entity_id: i32, attribute: u32) -> Packet {
        let mut body = Vec::with_capacity(80);
        put_varint(entity_id as u32, &mut body);
        put_varint(1, &mut body);
        put_varint(attribute, &mut body);
        body.extend(f64::from(WALKING_SPEED).to_be_bytes());
        let slowdown = FROZEN_SLOWDOWN * (self.frozen as f32 / FULLY_FROZEN as f32);
        let modifiers = [
            (
                self.sprinting,
                "minecraft:sprinting",
                SPRINT_BONUS,
                MULTIPLY_TOTAL,
            ),
            (self.frozen > 0, "minecraft:powder_snow", slowdown, ADD),
        ];
        let count = modifiers.iter().filter(|modifier| modifier.0).count();
        put_varint(count as u32, &mut body);
        for (_, name, amount, operation) in modifiers.into_iter().filter(|modifier| modifier.0) {
            put_string(name, &mut body);
            body.extend(f64::from(amount).to_be_bytes());
            put_varint(operation, &mut body);
        }
        Packet {
            id: clientbound::UPDATE_ATTRIBUTES,
            body,
        }
    }
}

#[cfg(test)]
mod tests;
