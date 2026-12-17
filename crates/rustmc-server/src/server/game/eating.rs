//! Server-authoritative eating and drinking: `Use Item` consumption timers,
//! onlooker animation metadata, food/saturation restoration, sounds, and item
//! remainders (`bowl`, `glass_bottle`, `bucket`).
//!
//! Why: the server owns food restoration, item consumption, remainders, and
//! animation broadcast so clients cannot eat instantaneously or duplicate food.
//!
//! Measured rules (official Java 26.3, docs/PROVENANCE.md):
//! - Only items with a `minecraft:consumable` component can be eaten/drunk by
//!   players (fish buckets carry `minecraft:food` without `minecraft:consumable`
//!   and cannot be eaten).
//! - Food items (`minecraft:food`) can be started when `can_always_eat`, when
//!   `food < 20`, or in Creative mode; non-food consumables (`milk_bucket`,
//!   `ominous_bottle`, `potion`) can always be started.
//! - Starting consumption broadcasts `Set Entity Data` (packet 101) LivingEntity
//!   index `8` (Byte): `0x01` (main hand active) or `0x03` (offhand active) to
//!   both actor and viewers. Stopping or finishing clears bit 0 (`0x00` main
//!   hand, `0x02` offhand).
//! - Duration is `round(consume_seconds * 20)` ticks (`32` standard foods, `16`
//!   `dried_kelp`, `40` `honey_bottle`). While consuming, viewers within 16
//!   blocks hear `consumable.sound` every 4 ticks starting after tick 8.
//! - On completion:
//!   - Applies `food = min(20, food + nutrition)` and
//!     `saturation = min(food, saturation + food.saturation)`.
//!   - Sends `Entity Event 9` (`FinishUsingItem`) to the actor.
//!   - Plays `consumable.sound` and (for foods) `minecraft:entity.player.burp`
//!     to the actor and viewers within 16 blocks.
//!   - In Survival/Adventure (not Creative), consumes 1 item from the active
//!     hand slot; if `minecraft:use_remainder` is set, places it in-place when
//!     the stack hits 0, or grants it into the inventory (dropping if full) when
//!     items remain.
//! - Cancels immediately (clearing hand-active metadata) on `Player Action`
//!   status `6` (`ShootArrowOrFinishEating`), hotbar slot switch, drop/swap,
//!   item change in the active hand slot, death, Spectator mode, or disconnect.
//!
//! Done: all 40 edible 26.3 foods + 3 drink consumables (`milk_bucket`,
//! `ominous_bottle`, `potion`), exact durations, onlooker animation metadata,
//! sounds, food/saturation updates, remainders (`bowl`, `glass_bottle`,
//! `bucket`), Creative non-consumption, and cancellation on item/slot change.
//!
//! Not done (status effects are out of scope for Job 4):
//! - `minecraft:chicken`: 30% Hunger (30 s)
//! - `minecraft:chorus_fruit`: random teleport
//! - `minecraft:enchanted_golden_apple`: Regeneration II (20 s), Resistance (5 m),
//!   Fire Resistance (5 m), Absorption IV (2 m)
//! - `minecraft:golden_apple`: Regeneration II (5 s), Absorption (2 m)
//! - `minecraft:honey_bottle`: remove Poison
//! - `minecraft:milk_bucket`: clear all effects
//! - `minecraft:ominous_bottle`: Bad Omen + `item.ominous_bottle.dispose` sound
//! - `minecraft:poisonous_potato`: 60% Poison (5 s)
//! - `minecraft:pufferfish`: Poison II (60 s), Hunger III (15 s), Nausea (15 s)
//! - `minecraft:rotten_flesh`: 80% Hunger (30 s)
//! - `minecraft:spider_eye`: Poison (5 s)
//! - `minecraft:suspicious_stew`: per-item `suspicious_stew_effects` component
//! - `minecraft:potion`: per-item `potion_contents` effects
//!
//! Sources: official 26.3 item component reports (`minecraft:food`,
//! `minecraft:consumable`, `minecraft:use_remainder`); direct measurements on
//! the official Java 26.3 server (docs/PROVENANCE.md); minecraft.wiki `Food`,
//! `Java Edition protocol/Entity metadata`, `Java Edition protocol/Packets`
//! (`Set Entity Data`, `Entity Event`, `Sound Effect`).

use std::sync::Arc;

use super::Game;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::storage::players::FULL_FOOD;
use crate::world::inventory::OFF_HAND_SLOT;

/// LivingEntity metadata index for hand-active flags (`0x01` active, `0x02` offhand).
const ENTITY_DATA_HAND_FLAGS_INDEX: u8 = 8;
/// Entity metadata serializer ID for Byte.
const ENTITY_DATA_TYPE_BYTE: u8 = 0;
/// End-of-metadata-list terminator byte.
const ENTITY_DATA_END: u8 = 0xFF;
const HAND_ACTIVE_BIT: u8 = 0x01;
const HAND_OFFHAND_BIT: u8 = 0x02;

/// Entity Event status `9`: finished using item (eat/drink completion).
const ENTITY_EVENT_FINISH_USING: u8 = 9;
/// Sound source `7` (`PLAYERS`), measured on official 26.3 eating/burp packets.
const SOUND_SOURCE_PLAYERS: u32 = 7;
/// Coordinates in clientbound Sound packets are fixed-point `pos * 8`.
const SOUND_COORD_SCALE: f64 = 8.0;
/// Maximum audible distance in blocks for eating/drinking sounds.
const CONSUME_SOUND_RANGE_SQ: f64 = 16.0 * 16.0;
/// Vanilla emits periodic munch/sip sounds to onlookers starting at elapsed >= 8, every 4 ticks.
const MUNCH_START_TICK: u32 = 8;
const MUNCH_INTERVAL_TICKS: u32 = 4;
const BURP_SOUND: &str = "minecraft:entity.player.burp";

/// Per-player active eating or drinking state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveConsume {
    /// `0` = main hand, `1` = offhand.
    pub hand: u8,
    /// Inventory slot holding the consumed item (`0..9` or `OFF_HAND_SLOT`).
    pub slot: u8,
    /// Namespaced item ID being consumed; changing the slot cancels consumption.
    pub item: String,
    /// Ticks remaining until completion.
    pub remaining_ticks: u32,
    /// Total duration in ticks (for periodic munch sound cadence).
    pub total_ticks: u32,
}

/// Encodes `Set Entity Data` (packet 101) for LivingEntity hand-active bitmask.
pub fn hand_active_metadata_packet(entity_id: i32, active: bool, offhand: bool) -> Packet {
    let mut flags = 0u8;
    if active {
        flags |= HAND_ACTIVE_BIT;
    }
    if offhand {
        flags |= HAND_OFFHAND_BIT;
    }
    let mut body = Vec::with_capacity(8);
    put_varint(entity_id as u32, &mut body);
    body.push(ENTITY_DATA_HAND_FLAGS_INDEX);
    body.push(ENTITY_DATA_TYPE_BYTE);
    body.push(flags);
    body.push(ENTITY_DATA_END);
    Packet {
        id: clientbound::SET_ENTITY_DATA,
        body,
    }
}

/// Encodes `Entity Event` (packet 34) with status `9` (`FinishUsingItem`).
pub fn finish_using_packet(entity_id: i32) -> Packet {
    let mut body = Vec::with_capacity(5);
    body.extend(entity_id.to_be_bytes());
    body.push(ENTITY_EVENT_FINISH_USING);
    Packet {
        id: clientbound::ENTITY_EVENT,
        body,
    }
}

/// Encodes clientbound `Sound` (packet 119) at a floating-point player position.
fn player_sound_packet(sound_id: u32, pos: [f64; 3], volume: f32, pitch: f32, seed: i64) -> Packet {
    let mut body = Vec::with_capacity(32);
    put_varint(sound_id.saturating_add(1), &mut body);
    put_varint(SOUND_SOURCE_PLAYERS, &mut body);
    for coord in pos {
        body.extend(((coord * SOUND_COORD_SCALE) as i32).to_be_bytes());
    }
    body.extend(volume.to_be_bytes());
    body.extend(pitch.to_be_bytes());
    body.extend(seed.to_be_bytes());
    Packet {
        id: clientbound::SOUND,
        body,
    }
}

/// Applies a food item's nutrition and saturation to `(food, saturation)`.
pub fn apply_food_values(
    food: u32,
    saturation: f32,
    nutrition: u32,
    added_saturation: f32,
) -> (u32, f32) {
    let new_food = food.saturating_add(nutrition).min(FULL_FOOD);
    let new_saturation = (saturation + added_saturation).min(new_food as f32);
    (new_food, new_saturation)
}

impl Game {
    /// Broadcasts LivingEntity hand-active metadata to the actor and viewers.
    fn broadcast_hand_active(
        &self,
        actor_id: ConnectionId,
        entity_id: i32,
        active: bool,
        offhand: bool,
    ) {
        let packet = Arc::new(hand_active_metadata_packet(entity_id, active, offhand));
        for (&viewer_id, viewer) in &self.players {
            if viewer_id == actor_id || viewer.seen.contains(&entity_id) {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    /// Plays a player-category sound at `pos` to nearby players (`include_actor`
    /// controls whether the actor themselves receives the sound).
    fn play_consume_sound(
        &mut self,
        actor_id: ConnectionId,
        sound_name: &str,
        pos: [f64; 3],
        volume: f32,
        pitch: f32,
        include_actor: bool,
    ) {
        let Some(sound_id) = self.ids.sound_event_id(sound_name) else {
            return;
        };
        let seed = self.random.next_long() as i64;
        let packet = Arc::new(player_sound_packet(sound_id, pos, volume, pitch, seed));
        for (&viewer_id, viewer) in &self.players {
            if !include_actor && viewer_id == actor_id {
                continue;
            }
            let dist_sq: f64 = viewer
                .position
                .iter()
                .zip(pos)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            if dist_sq <= CONSUME_SOUND_RANGE_SQ {
                viewer.handle.send(Outgoing::Shared(Arc::clone(&packet)));
            }
        }
    }

    /// Attempts to start eating or drinking `stack` in `hand` (`0` = main, `1` = offhand).
    pub(super) fn try_start_consuming(
        &mut self,
        id: ConnectionId,
        hand: u8,
        slot: u8,
        stack: &ItemStack,
    ) -> bool {
        let Some(consumable) = self.items.consumable(stack.item()).cloned() else {
            return false;
        };
        let food = self.items.food(stack.item());
        let Some((mode, current_food, entity_id)) = self
            .players
            .get(&id)
            .map(|p| (p.game_mode, p.health.food, p.entity_id))
        else {
            return false;
        };
        if mode == GameMode::Spectator {
            return false;
        }
        if let Some(food) = food
            && !food.can_always_eat
            && current_food >= FULL_FOOD
            && mode != GameMode::Creative
        {
            return false;
        }
        // Cancel any previous consumption cleanly first.
        self.cancel_consuming(id);

        if consumable.consume_ticks == 0 {
            let immediate = ActiveConsume {
                hand,
                slot,
                item: stack.item().to_owned(),
                remaining_ticks: 0,
                total_ticks: 0,
            };
            self.finish_consuming(id, &immediate);
            return true;
        }

        if let Some(player) = self.players.get_mut(&id) {
            player.consuming = Some(ActiveConsume {
                hand,
                slot,
                item: stack.item().to_owned(),
                remaining_ticks: consumable.consume_ticks,
                total_ticks: consumable.consume_ticks,
            });
        }
        self.broadcast_hand_active(id, entity_id, true, hand == 1);
        true
    }

    /// Cancels an active consumption and clears hand-active metadata.
    pub(super) fn cancel_consuming(&mut self, id: ConnectionId) {
        let cleared = self
            .players
            .get_mut(&id)
            .and_then(|p| p.consuming.take().map(|c| (p.entity_id, c.hand == 1)));
        if let Some((entity_id, offhand)) = cleared {
            self.broadcast_hand_active(id, entity_id, false, offhand);
        }
    }

    /// Advances active eating/drinking timers by one server tick.
    pub(super) fn tick_consuming(&mut self) {
        let active: Vec<(ConnectionId, ActiveConsume)> = self
            .players
            .iter()
            .filter_map(|(&id, p)| p.consuming.clone().map(|c| (id, c)))
            .collect();

        for (id, mut state) in active {
            let valid = self.players.get(&id).is_some_and(|p| {
                if p.health.dead || p.game_mode == GameMode::Spectator {
                    return false;
                }
                let expected_slot = if state.hand == 0 {
                    p.inventory.held_slot()
                } else {
                    OFF_HAND_SLOT
                };
                if expected_slot != state.slot {
                    return false;
                }
                p.inventory
                    .get_slot(state.slot)
                    .is_some_and(|s| s.item() == state.item)
            });
            if !valid {
                self.cancel_consuming(id);
                continue;
            }

            state.remaining_ticks = state.remaining_ticks.saturating_sub(1);
            let elapsed = state.total_ticks.saturating_sub(state.remaining_ticks);

            if state.remaining_ticks == 0 {
                self.finish_consuming(id, &state);
            } else {
                if let Some(player) = self.players.get_mut(&id) {
                    player.consuming = Some(state.clone());
                }
                if elapsed >= MUNCH_START_TICK
                    && (elapsed - MUNCH_START_TICK).is_multiple_of(MUNCH_INTERVAL_TICKS)
                    && let Some(pos) = self.players.get(&id).map(|p| p.position)
                {
                    let sound = self
                        .items
                        .consumable(&state.item)
                        .map_or("minecraft:entity.generic.eat", |c| c.sound.as_str())
                        .to_owned();
                    let pitch = 0.8 + self.random.next_float() * 0.4;
                    self.play_consume_sound(id, &sound, pos, 0.5, pitch, false);
                }
            }
        }
    }

    /// Completes consumption: restores food/saturation, sends Entity Event 9
    /// and sounds, clears hand-active metadata, and consumes 1 item with
    /// optional remainder in Survival/Adventure.
    fn finish_consuming(&mut self, id: ConnectionId, state: &ActiveConsume) {
        let food_info = self.items.food(&state.item);
        let sound_name = self
            .items
            .consumable(&state.item)
            .map_or("minecraft:entity.generic.eat", |c| c.sound.as_str())
            .to_owned();
        let remainder_name = self.items.use_remainder(&state.item).map(str::to_owned);

        let mut overflow_remainder: Option<ItemStack> = None;
        let Some((entity_id, pos)) = self.players.get_mut(&id).map(|player| {
            player.consuming = None;
            let entity_id = player.entity_id;
            let pos = player.position;

            // 1. Tell the actor consumption finished (Entity Event 9), matching
            // official 26.3 packet order (Entity Event before Set Health).
            player
                .handle
                .send(Outgoing::Packet(finish_using_packet(entity_id)));

            // 2. Apply food nutrition and saturation.
            if let Some(food) = food_info {
                let (new_food, new_sat) = apply_food_values(
                    player.health.food,
                    player.health.saturation,
                    food.nutrition,
                    food.saturation,
                );
                let changed = new_food != player.health.food
                    || (new_sat - player.health.saturation).abs() > f32::EPSILON;
                player.health.food = new_food;
                player.health.saturation = new_sat;
                if changed || player.health.needs_health_sync() {
                    let pkt = player.health.sync_packet();
                    player.handle.send(Outgoing::Packet(pkt));
                }
            }

            // 3. Consume 1 item and apply remainder outside Creative.
            if player.game_mode != GameMode::Creative
                && let Some(stack) = player.inventory.get_slot(state.slot).cloned()
            {
                let before = player.slots();
                let remainder = remainder_name.as_deref().and_then(|name| {
                    let max = self.items.max_stack(name)?;
                    ItemStack::try_new(name, 1, max).ok()
                });
                if stack.count() <= 1 {
                    let _ = player.inventory.set_slot(state.slot, remainder);
                } else if let Ok((_, Some(rest))) = stack.split(1) {
                    let _ = player.inventory.set_slot(state.slot, Some(rest));
                    if let Some(rem) = remainder
                        && player.inventory.grant_item(rem.clone()).is_err()
                    {
                        overflow_remainder = Some(rem);
                    }
                }
                player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
            }

            (entity_id, pos)
        }) else {
            return;
        };

        if let Some(rem) = overflow_remainder {
            self.throw(id, rem);
        }

        // 4. Broadcast finish sounds and clear hand-active metadata.
        let eat_pitch = 0.8 + self.random.next_float() * 0.4;
        self.play_consume_sound(id, &sound_name, pos, 1.0, eat_pitch, true);
        if food_info.is_some() {
            let burp_pitch = 0.9 + self.random.next_float() * 0.1;
            self.play_consume_sound(id, BURP_SOUND, pos, 0.5, burp_pitch, true);
        }
        self.broadcast_hand_active(id, entity_id, false, state.hand == 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_active_metadata_matches_official_26_3_wire_bytes() {
        // Measured on official 26.3 for entity_id = 5083 (varint db 27):
        // mainhand start: db27 08 00 01 ff
        // mainhand stop:  db27 08 00 00 ff
        // offhand start:  db27 08 00 03 ff
        // offhand stop:   db27 08 00 02 ff
        assert_eq!(
            hand_active_metadata_packet(5083, true, false).body,
            vec![0xdb, 0x27, 0x08, 0x00, 0x01, 0xff]
        );
        assert_eq!(
            hand_active_metadata_packet(5083, false, false).body,
            vec![0xdb, 0x27, 0x08, 0x00, 0x00, 0xff]
        );
        assert_eq!(
            hand_active_metadata_packet(5083, true, true).body,
            vec![0xdb, 0x27, 0x08, 0x00, 0x03, 0xff]
        );
        assert_eq!(
            hand_active_metadata_packet(5083, false, true).body,
            vec![0xdb, 0x27, 0x08, 0x00, 0x02, 0xff]
        );
    }

    #[test]
    fn finish_using_event_matches_official_26_3_wire_bytes() {
        // Entity 5083 (0x000013db), status 9 -> 000013db09
        assert_eq!(
            finish_using_packet(5083).body,
            vec![0x00, 0x00, 0x13, 0xdb, 0x09]
        );
    }

    #[test]
    fn food_restoration_caps_food_at_20_and_saturation_at_food() {
        // Apple from (12, 0.0) -> (16, 2.4)
        assert_eq!(apply_food_values(12, 0.0, 4, 2.4), (16, 2.4));
        // Dried kelp from (16, 2.4) -> (17, 3.0)
        assert_eq!(apply_food_values(16, 2.4, 1, 0.6), (17, 3.0));
        // Honey bottle from (17, 3.0) -> (20, 4.2)
        let (f, s) = apply_food_values(17, 3.0, 6, 1.2);
        assert_eq!(f, 20);
        assert!((s - 4.2).abs() < 1e-5);
        // Golden carrot (nut=6, sat=14.4) from (6, 0.0) -> food=12, sat capped at 12.0!
        assert_eq!(apply_food_values(6, 0.0, 6, 14.4), (12, 12.0));
    }
}
