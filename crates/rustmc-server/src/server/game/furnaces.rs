//! Furnaces, smokers, and blast furnaces: opening, clicking via
//! `world::container::Window`, per-tick smelting while nobody looks, `lit`
//! block-state updates, multi-viewer sync, breaking drops, and official 26.3
//! chunk `block_entities` persistence.
//!
//! Why: furnaces run autonomously in loaded chunks, consume measured fuel
//! durations, cook recipes from official 26.3 data (at 2x speed in smokers
//! and blast furnaces), and save/load in the exact official chunk format.
//! Done: `minecraft:furnace`, `minecraft:smoker`, `minecraft:blast_furnace`;
//! `Open Screen`, `Set Container Content`, `Set Container Slot`, `Set
//! Container Data`, `Close Container`; all 7 click modes and fuel/smelt
//! shift-click routing via `Layout::Furnace`; exact tick progression, fuel
//! runout cooldown (-2/tick), `lava_bucket` -> `bucket` remainder,
//! `wet_sponge` + `bucket` -> `water_bucket`, `lit` block state, autonomous
//! ticking with no viewers, breaking drops, crash-safe journaling, and
//! official 26.3 NBT persistence.
//! Not done: awarding stored `RecipesUsed` experience when taking output
//! (tracked for later), furnace recipe book tab auto-fill, ambient crackle
//! sound.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Open Screen, Set
//! Container Data, Set Container Content, Set Container Slot); menu ids,
//! titles, 26.3 NBT schema (`lit_time_remaining`, `lit_total_time`,
//! `cooking_time_spent`, `cooking_total_time`, `speed_multiplier`,
//! `RecipesUsed`), fuel burn durations, and exact tick transitions were
//! measured against the official Java 26.3 server (`docs/PROVENANCE.md`).

use std::collections::{BTreeMap, HashSet};

use super::Game;
use super::clicks::ClickPacket;
use super::use_block::{prop, split_state, with_props};
use super::windows::{
    OpenKind, OpenWindow, PLAYER_OFF_HAND_WINDOW_SLOT, container_content_packet,
    container_slot_packet, open_screen_packet,
};
use crate::item::{ItemStack, default_max_stack};
use crate::java_packets::play::clientbound;
use crate::java_wire::put_varint;
use crate::net::framing::Packet;
use crate::recipes::{FurnaceKind, Recipes};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::items::ItemTable;
use crate::server::join::GameMode;
use crate::storage::container_journal::ContainerEdit;
use crate::storage::furnaces::{
    FURNACE_SLOTS, FurnaceData, furnace_kind_from_id, furnace_tag, read_furnace_entity,
};
use crate::world::container::{Facts, FurnaceFacts, Layout, PLAYER_STORAGE, Window};
use crate::world::inventory::OFF_HAND_SLOT;

type BlockPos = (i32, i32, i32);

/// Slot indices inside a furnace window.
const INPUT_SLOT: usize = 0;
const FUEL_SLOT: usize = 1;
const OUTPUT_SLOT: usize = 2;

/// `Set Container Data` property indices for furnaces.
const PROP_LIT_REMAINING: i16 = 0;
const PROP_LIT_TOTAL: i16 = 1;
const PROP_COOK_SPENT: i16 = 2;
const PROP_COOK_TOTAL: i16 = 3;

/// In-memory store of loaded/active furnace, smoker, and blast furnace states.
#[derive(Debug, Default)]
pub(super) struct Furnaces {
    pub blocks: BTreeMap<BlockPos, FurnaceData>,
    pub loaded_chunks: HashSet<(i32, i32)>,
}

/// Reference to an open furnace screen held by one player.
#[derive(Debug, Clone)]
pub(super) struct OpenFurnace {
    pub pos: BlockPos,
    pub kind: FurnaceKind,
    pub block_name: String,
    /// Last 4 `Set Container Data` values sent to this viewer.
    pub last_data: [i16; 4],
}

/// Maps a furnace block name to `(kind, menu_type, title_key)`.
pub(super) fn classify_furnace_block(
    base: &str,
) -> Option<(FurnaceKind, &'static str, &'static str)> {
    match base {
        "minecraft:furnace" => Some((
            FurnaceKind::Furnace,
            "minecraft:furnace",
            "container.furnace",
        )),
        "minecraft:smoker" => Some((FurnaceKind::Smoking, "minecraft:smoker", "container.smoker")),
        "minecraft:blast_furnace" => Some((
            FurnaceKind::Blasting,
            "minecraft:blast_furnace",
            "container.blast_furnace",
        )),
        _ => None,
    }
}

/// Clientbound `Set Container Data` packet (window property update).
pub(super) fn container_data_packet(window_id: u32, property: i16, value: i16) -> Packet {
    let mut body = Vec::with_capacity(8);
    put_varint(window_id, &mut body);
    body.extend(property.to_be_bytes());
    body.extend(value.to_be_bytes());
    Packet {
        id: clientbound::CONTAINER_SET_DATA,
        body,
    }
}

fn furnace_properties(data: &FurnaceData) -> [i16; 4] {
    [
        data.lit_time_remaining as i16,
        data.lit_total_time as i16,
        data.cooking_time_spent as i16,
        data.cooking_total_time as i16,
    ]
}

/// Outcome of advancing one furnace by one game tick.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TickOutcome {
    pub lit_changed: Option<bool>,
    pub slots_changed: [bool; FURNACE_SLOTS],
    pub data_changed: bool,
    pub finished_item: bool,
}

/// Advances one furnace by one game tick according to the official 26.3 rules.
pub(crate) fn step_furnace(
    data: &mut FurnaceData,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) -> TickOutcome {
    let mut out = TickOutcome::default();
    let before_props = furnace_properties(data);
    let was_lit = data.lit_time_remaining > 0;

    if data.lit_time_remaining > 0 {
        data.lit_time_remaining -= 1;
    }

    let can_burn = current_smelt_target(data, recipes, items);

    // Ignite new fuel if unlit, input can smelt into output, and fuel slot has fuel.
    if data.lit_time_remaining == 0
        && can_burn.is_some()
        && let Some(fuel_stack) = &data.slots[FUEL_SLOT]
    {
        let burn = recipes.map_or(0, |r| r.fuels.ticks_for(data.kind, fuel_stack.item()));
        if burn > 0 {
            let is_lava_bucket = fuel_stack.item() == "minecraft:lava_bucket";
            if let Some(stack) = data.slots[FUEL_SLOT].take()
                && let Ok((_, rest)) = stack.split(1)
            {
                data.slots[FUEL_SLOT] = rest;
            }
            if is_lava_bucket && data.slots[FUEL_SLOT].is_none() {
                let max = items
                    .max_stack("minecraft:bucket")
                    .unwrap_or_else(|| default_max_stack("minecraft:bucket"));
                data.slots[FUEL_SLOT] = ItemStack::try_new("minecraft:bucket", 1, max).ok();
            }
            data.lit_time_remaining = burn;
            data.lit_total_time = burn;
            out.slots_changed[FUEL_SLOT] = true;
        }
    }

    let is_lit = data.lit_time_remaining > 0;
    if is_lit && let Some((recipe_name, result_id, cook_total)) = can_burn {
        if data.cooking_total_time == 0 {
            data.cooking_total_time = cook_total;
        }
        data.cooking_time_spent = data.cooking_time_spent.saturating_add(1);
        if data.cooking_time_spent >= data.cooking_total_time {
            data.cooking_time_spent = 0;
            let consumed_wet_sponge = data.slots[INPUT_SLOT]
                .as_ref()
                .is_some_and(|s| s.item() == "minecraft:wet_sponge");
            // Consume 1 input.
            if let Some(input) = data.slots[INPUT_SLOT].take()
                && let Ok((_, rest)) = input.split(1)
            {
                data.slots[INPUT_SLOT] = rest;
            }
            out.slots_changed[INPUT_SLOT] = true;

            // Add 1 output.
            let max = items
                .max_stack(&result_id)
                .unwrap_or_else(|| default_max_stack(&result_id));
            match &mut data.slots[OUTPUT_SLOT] {
                Some(existing) => {
                    existing.add(1);
                }
                empty => {
                    *empty = ItemStack::try_new(&result_id, 1, max).ok();
                }
            }
            out.slots_changed[OUTPUT_SLOT] = true;

            // Wet sponge fills an empty bucket in the fuel slot with water.
            if consumed_wet_sponge
                && data.slots[FUEL_SLOT]
                    .as_ref()
                    .is_some_and(|s| s.item() == "minecraft:bucket" && s.count() == 1)
            {
                let wb_max = items
                    .max_stack("minecraft:water_bucket")
                    .unwrap_or_else(|| default_max_stack("minecraft:water_bucket"));
                data.slots[FUEL_SLOT] =
                    ItemStack::try_new("minecraft:water_bucket", 1, wb_max).ok();
                out.slots_changed[FUEL_SLOT] = true;
            }

            *data.recipes_used.entry(recipe_name).or_insert(0) += 1;
            data.cooking_total_time = next_cooking_total(data, recipes);
            out.finished_item = true;
        }
    } else if can_burn.is_none() {
        data.cooking_time_spent = 0;
    } else if data.cooking_time_spent > 0 {
        // Fuel ran out mid-cook: cool down by 2 ticks per tick.
        data.cooking_time_spent = data.cooking_time_spent.saturating_sub(2);
    }

    if is_lit != was_lit {
        out.lit_changed = Some(is_lit);
    }
    out.data_changed = furnace_properties(data) != before_props;
    out
}

/// Returns `(recipe_name, result_item_id, effective_cooking_time)` if slot 0
/// has a matching recipe for `data.kind` whose result fits in slot 2.
fn current_smelt_target(
    data: &FurnaceData,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) -> Option<(String, String, u16)> {
    let recipes = recipes?;
    let input = data.slots[INPUT_SLOT].as_ref()?;
    let recipe = recipes.smelt(data.kind, input.item())?;
    let max = items
        .max_stack(&recipe.result_id)
        .unwrap_or_else(|| default_max_stack(&recipe.result_id));
    let fits = match &data.slots[OUTPUT_SLOT] {
        None => true,
        Some(out) => {
            out.item() == recipe.result_id
                && out.components().is_empty()
                && out.count() < max.min(out.max_stack())
        }
    };
    fits.then(|| {
        (
            recipe.name.clone(),
            recipe.result_id.clone(),
            recipe.cooking_time(data.kind),
        )
    })
}

fn next_cooking_total(data: &FurnaceData, recipes: Option<&Recipes>) -> u16 {
    let Some(recipes) = recipes else {
        return 0;
    };
    let Some(input) = data.slots[INPUT_SLOT].as_ref() else {
        return 0;
    };
    recipes
        .smelt(data.kind, input.item())
        .map_or(0, |r| r.cooking_time(data.kind))
}

impl Game {
    /// Loads any saved furnace block entities for chunk `(cx, cz)` into
    /// `self.furnaces` so active furnaces tick even before anyone opens them.
    pub(super) fn ensure_chunk_furnaces(&mut self, cx: i32, cz: i32) {
        if self.furnaces.loaded_chunks.contains(&(cx, cz)) {
            return;
        }
        self.furnaces.loaded_chunks.insert((cx, cz));
        match self
            .source
            .files
            .load_chunk_furnaces(cx, cz, |item| self.items.max_stack(item))
        {
            Ok(loaded) => {
                for (pos, data) in loaded {
                    self.furnaces.blocks.entry(pos).or_insert(data);
                }
            }
            Err(error) => {
                crate::server::log::event(
                    "furnace_load_failed",
                    &[("cx", &cx), ("cz", &cz), ("error", &error)],
                );
            }
        }
    }

    /// Replays recovered furnace edits from the shared container journal.
    pub(super) fn replay_furnace_edit(&mut self, edit: &ContainerEdit) -> bool {
        match edit {
            ContainerEdit::Set { pos, tag } => {
                let Some((_, data)) = read_furnace_entity(tag, |item| self.items.max_stack(item))
                else {
                    return false;
                };
                self.ensure_chunk_furnaces(pos.0.div_euclid(16), pos.2.div_euclid(16));
                self.furnaces.blocks.insert(*pos, data);
                self.store.mark_dirty(pos.0, pos.2);
                true
            }
            ContainerEdit::Remove { pos } => {
                self.ensure_chunk_furnaces(pos.0.div_euclid(16), pos.2.div_euclid(16));
                if self.furnaces.blocks.remove(pos).is_some() {
                    self.store.mark_dirty(pos.0, pos.2);
                }
                false
            }
        }
    }

    /// Drops furnace state for chunks unloaded from `ChunkStore`.
    pub(super) fn prune_unloaded_furnaces(&mut self) {
        let store = &self.store;
        self.furnaces
            .loaded_chunks
            .retain(|chunk| store.column(*chunk).is_some());
        self.furnaces.blocks.retain(|pos, _| {
            store
                .column((pos.0.div_euclid(16), pos.2.div_euclid(16)))
                .is_some()
        });
    }

    /// Whether `pos` still holds the furnace block `open.block_name`.
    pub(super) fn furnace_block_intact(&self, open: &OpenFurnace) -> bool {
        self.store
            .block(open.pos.0, open.pos.1, open.pos.2)
            .and_then(|st| self.source.tables.state_name(st))
            .is_some_and(|name| split_state(name).0 == open.block_name)
    }

    /// Opens a furnace, smoker, or blast furnace screen if `base` matches.
    pub(super) fn try_open_furnace(
        &mut self,
        id: ConnectionId,
        pos: BlockPos,
        sequence: u32,
        base: &str,
    ) -> bool {
        let Some((kind, menu_name, title_key)) = classify_furnace_block(base) else {
            return false;
        };
        let Some(menu_id) = self.ids.menu_id(menu_name) else {
            return false;
        };

        if !self.close_open_window(id, false) {
            self.put_held_back(id);
        }

        self.ensure_chunk_furnaces(pos.0.div_euclid(16), pos.2.div_euclid(16));
        let (mut slots, props) = match self.furnaces.blocks.get(&pos) {
            Some(data) => (data.slots.to_vec(), furnace_properties(data)),
            None => (vec![None; FURNACE_SLOTS], [0; 4]),
        };

        let Some(player) = self.players.get_mut(&id) else {
            return true;
        };
        let window_id = player.next_open_window_id();
        let open = OpenFurnace {
            pos,
            kind,
            block_name: base.to_owned(),
            last_data: props,
        };
        let mut window = OpenWindow {
            window_id,
            state_id: 0,
            kind: OpenKind::Furnace(open),
        };
        let state_id = window.next_state();
        slots.extend(player.read_player_storage());
        let cursor = player.held.cursor.clone();
        player.open_window = Some(window);

        player.handle.send(Outgoing::Packet(open_screen_packet(
            window_id, menu_id, title_key,
        )));
        player
            .handle
            .send(Outgoing::Packet(container_content_packet(
                window_id,
                state_id,
                &slots,
                cursor.as_ref(),
                &self.ids,
                &self.dynamic_ids,
            )));
        for (prop_id, &val) in [
            PROP_LIT_REMAINING,
            PROP_LIT_TOTAL,
            PROP_COOK_SPENT,
            PROP_COOK_TOTAL,
        ]
        .iter()
        .zip(&props)
        {
            player.handle.send(Outgoing::Packet(container_data_packet(
                window_id, *prop_id, val,
            )));
        }
        player.acknowledge(sequence);
        true
    }

    pub(super) fn read_furnace_slots(&self, pos: BlockPos) -> Vec<Option<ItemStack>> {
        match self.furnaces.blocks.get(&pos) {
            Some(data) => data.slots.to_vec(),
            None => vec![None; FURNACE_SLOTS],
        }
    }

    /// Handles a `Click Container` packet inside an open furnace window.
    pub(super) fn click_furnace_window(
        &mut self,
        id: ConnectionId,
        packet: ClickPacket,
        open: OpenFurnace,
    ) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        if player.game_mode == GameMode::Spectator {
            self.resync_open_window(id);
            return;
        }
        let mut before = self.read_furnace_slots(open.pos);
        before.extend(player.read_player_storage());
        let before_off_hand = player.inventory.get_slot(OFF_HAND_SLOT).cloned();

        let (after, after_off_hand, thrown) = {
            let Some(player) = self.players.get_mut(&id) else {
                return;
            };
            let items = &self.items;
            let recipes = self.recipes.as_ref();
            let kind = open.kind;
            let worn = |item: &str| items.worn(item).map(|w| w.slot);
            let fuel_pred = |item: &str| recipes.is_some_and(|r| r.fuels.is_fuel(kind, item));
            let smelt_pred = |item: &str| recipes.is_some_and(|r| r.smelt(kind, item).is_some());
            let mut window = Window {
                layout: Layout::Furnace,
                slots: before.clone(),
                hidden_off_hand: before_off_hand.clone(),
                cursor: player.held.cursor.take(),
                facts: Facts {
                    worn: &worn,
                    creative: player.game_mode == GameMode::Creative,
                    furnace: Some(FurnaceFacts {
                        is_fuel: &fuel_pred,
                        can_smelt: &smelt_pred,
                    }),
                },
                thrown: Vec::new(),
            };
            window.click(packet.click, &mut player.held.drag);
            player.held.cursor = window.cursor;
            (window.slots, window.hidden_off_hand, window.thrown)
        };

        // Apply furnace slot changes.
        let mut changed_slots = [false; FURNACE_SLOTS];
        let mut any_furnace_change = false;
        let input_item_changed = before[INPUT_SLOT].as_ref().map(ItemStack::item)
            != after[INPUT_SLOT].as_ref().map(ItemStack::item);
        for slot in 0..FURNACE_SLOTS {
            if before[slot] != after[slot] {
                changed_slots[slot] = true;
                any_furnace_change = true;
            }
        }
        let mut updated_props = None;
        if any_furnace_change {
            self.ensure_chunk_furnaces(open.pos.0.div_euclid(16), open.pos.2.div_euclid(16));
            let data = self
                .furnaces
                .blocks
                .entry(open.pos)
                .or_insert_with(|| FurnaceData::empty(open.kind));
            for slot in 0..FURNACE_SLOTS {
                if changed_slots[slot] {
                    data.slots[slot] = after[slot].clone();
                }
            }
            if input_item_changed {
                data.cooking_time_spent = 0;
                data.cooking_total_time = next_cooking_total(data, self.recipes.as_ref());
                updated_props = Some(furnace_properties(data));
            }
            self.record_furnace_change(open.pos);
        }

        // Apply player inventory storage & off-hand changes.
        let off_hand_changed = before_off_hand != after_off_hand;
        if let Some(player) = self.players.get_mut(&id) {
            for offset in 0..PLAYER_STORAGE {
                let slot = FURNACE_SLOTS + offset;
                if before[slot] != after[slot] {
                    player.write_player_storage(offset, after[slot].clone());
                }
            }
            if off_hand_changed {
                let _ = player
                    .inventory
                    .set_slot(OFF_HAND_SLOT, after_off_hand.clone());
                player.send_window_slot(
                    PLAYER_OFF_HAND_WINDOW_SLOT,
                    after_off_hand.as_ref(),
                    &self.ids,
                    &self.dynamic_ids,
                );
            }
        }

        self.sync_clicked_open_window(id, &packet, &before, &after);

        // Broadcast changed furnace slots to other viewers, and updated progress data to all viewers.
        if any_furnace_change {
            for (&other_id, other) in &mut self.players {
                if other_id == id {
                    continue;
                }
                let Some(win) = &mut other.open_window else {
                    continue;
                };
                if !matches!(&win.kind, OpenKind::Furnace(f) if f.pos == open.pos) {
                    continue;
                }
                for (slot, changed) in changed_slots.iter().enumerate() {
                    if *changed {
                        let wid = win.window_id;
                        let st = win.next_state();
                        other.handle.send(Outgoing::Packet(container_slot_packet(
                            wid,
                            st,
                            slot as i16,
                            after[slot].as_ref(),
                            &self.ids,
                            &self.dynamic_ids,
                        )));
                    }
                }
            }
        }
        if let Some(props) = updated_props {
            self.sync_furnace_data_to_viewers(open.pos, props);
        }

        for stack in thrown {
            self.throw(id, stack);
        }
    }

    /// Advances every loaded active furnace by one tick, even when no player
    /// has its window open.
    pub(super) fn tick_furnaces(&mut self) {
        let positions: Vec<BlockPos> = self.furnaces.blocks.keys().copied().collect();
        for pos in positions {
            // Skip furnaces in unloaded chunks or whose block is no longer a furnace.
            let Some(block_state) = self.store.block(pos.0, pos.1, pos.2) else {
                continue;
            };
            let Some(state_str) = self.source.tables.state_name(block_state) else {
                continue;
            };
            let (base, _) = split_state(state_str);
            if furnace_kind_from_id(base).is_none() {
                continue;
            }
            let Some(data) = self.furnaces.blocks.get_mut(&pos) else {
                continue;
            };
            if data.lit_time_remaining == 0
                && data.cooking_time_spent == 0
                && (data.slots[INPUT_SLOT].is_none() || data.slots[FUEL_SLOT].is_none())
            {
                continue;
            }
            let outcome = step_furnace(data, self.recipes.as_ref(), &self.items);
            let props = furnace_properties(data);
            let slots_snapshot = if outcome.slots_changed.iter().any(|&c| c) {
                Some(data.slots.clone())
            } else {
                None
            };

            if let Some(lit) = outcome.lit_changed {
                self.set_furnace_lit_state(pos, lit);
            }
            if let Some(slots) = slots_snapshot {
                self.record_furnace_change(pos);
                self.sync_furnace_slots_to_viewers(pos, &slots, outcome.slots_changed);
            } else if outcome.data_changed {
                self.store.mark_dirty(pos.0, pos.2);
            }
            if outcome.data_changed {
                self.sync_furnace_data_to_viewers(pos, props);
            }
        }
    }

    fn set_furnace_lit_state(&mut self, pos: BlockPos, lit: bool) {
        let Some(current) = self.store.block(pos.0, pos.1, pos.2) else {
            return;
        };
        let Some(state_str) = self.source.tables.state_name(current).map(str::to_owned) else {
            return;
        };
        let (base, props) = split_state(&state_str);
        if classify_furnace_block(base).is_none() {
            return;
        }
        let lit_str = if lit { "true" } else { "false" };
        if prop(props, "lit") == Some(lit_str) {
            return;
        }
        let next_key = with_props(base, props, &[("lit", lit_str)]);
        if let Ok(next) = self.source.tables.state(&next_key) {
            let _ = self.set_block(pos, next.id);
        }
    }

    fn sync_furnace_slots_to_viewers(
        &mut self,
        pos: BlockPos,
        slots: &[Option<ItemStack>; FURNACE_SLOTS],
        changed: [bool; FURNACE_SLOTS],
    ) {
        for player in self.players.values_mut() {
            let Some(win) = &mut player.open_window else {
                continue;
            };
            if !matches!(&win.kind, OpenKind::Furnace(f) if f.pos == pos) {
                continue;
            }
            for (slot, &is_changed) in changed.iter().enumerate() {
                if is_changed {
                    let wid = win.window_id;
                    let st = win.next_state();
                    player.handle.send(Outgoing::Packet(container_slot_packet(
                        wid,
                        st,
                        slot as i16,
                        slots[slot].as_ref(),
                        &self.ids,
                        &self.dynamic_ids,
                    )));
                }
            }
        }
    }

    fn sync_furnace_data_to_viewers(&mut self, pos: BlockPos, props: [i16; 4]) {
        for player in self.players.values_mut() {
            let Some(win) = &mut player.open_window else {
                continue;
            };
            let wid = win.window_id;
            let OpenKind::Furnace(open) = &mut win.kind else {
                continue;
            };
            if open.pos != pos {
                continue;
            }
            for (idx, &val) in props.iter().enumerate() {
                if open.last_data[idx] != val {
                    open.last_data[idx] = val;
                    player.handle.send(Outgoing::Packet(container_data_packet(
                        wid, idx as i16, val,
                    )));
                }
            }
        }
    }

    fn record_furnace_change(&mut self, pos: BlockPos) {
        self.store.mark_dirty(pos.0, pos.2);
        if let Some(data) = self.furnaces.blocks.get(&pos) {
            let edit = ContainerEdit::Set {
                pos,
                tag: furnace_tag(pos, data),
            };
            if let Err(error) = self.container_journal.append(&edit) {
                crate::server::log::event("container_journal_failed", &[("error", &error)]);
            }
        }
    }

    /// Closes viewers and drops all items when a furnace/smoker/blast furnace
    /// is broken.
    pub(super) fn on_block_broken_furnace(&mut self, pos: BlockPos, old_state: u32) {
        let Some(old_name) = self.source.tables.state_name(old_state).map(str::to_owned) else {
            return;
        };
        let (base, _) = split_state(&old_name);
        if classify_furnace_block(base).is_none() {
            return;
        }
        let viewers: Vec<ConnectionId> = self
            .players
            .iter()
            .filter_map(|(&pid, p)| {
                matches!(
                    &p.open_window,
                    Some(OpenWindow {
                        kind: OpenKind::Furnace(f),
                        ..
                    }) if f.pos == pos
                )
                .then_some(pid)
            })
            .collect();
        for viewer in viewers {
            self.close_open_window(viewer, true);
        }
        self.ensure_chunk_furnaces(pos.0.div_euclid(16), pos.2.div_euclid(16));
        if let Some(data) = self.furnaces.blocks.remove(&pos) {
            self.store.mark_dirty(pos.0, pos.2);
            if let Err(error) = self
                .container_journal
                .append(&ContainerEdit::Remove { pos })
            {
                crate::server::log::event("container_journal_failed", &[("error", &error)]);
            }
            for stack in data.slots.into_iter().flatten() {
                self.spawn_item(stack, pos);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::{Ingredient, SmeltRecipe};

    fn test_recipes() -> Recipes {
        let mut r = Recipes {
            // The official `coals` tag; the other fuels used here need no tag.
            fuels: crate::recipes::fuels::FuelTable::from_tags(|tag| match tag {
                "coals" => vec!["minecraft:coal".to_owned()],
                _ => Vec::new(),
            }),
            ..Recipes::default()
        };
        let make = |name: &str, ing: &str, res: &str| SmeltRecipe {
            name: name.to_owned(),
            ingredient: Ingredient::from_single(ing),
            result_id: res.to_owned(),
            base_cooking_time: 200,
            experience: 0.1,
        };
        r.smelting.push(make(
            "minecraft:stone",
            "minecraft:cobblestone",
            "minecraft:stone",
        ));
        r.smelting.push(make(
            "minecraft:sponge",
            "minecraft:wet_sponge",
            "minecraft:sponge",
        ));
        r.blasting.push(make(
            "minecraft:iron_ingot_from_blasting_raw_iron",
            "minecraft:raw_iron",
            "minecraft:iron_ingot",
        ));
        r.smoking.push(make(
            "minecraft:baked_potato_from_smoking",
            "minecraft:potato",
            "minecraft:baked_potato",
        ));
        r.build_indices();
        r
    }

    #[test]
    fn two_sticks_smelt_one_cobblestone_on_exact_tick_200() {
        let recipes = test_recipes();
        let items = ItemTable::default();
        let mut data = FurnaceData::empty(FurnaceKind::Furnace);
        data.slots[0] = Some(ItemStack::try_new("minecraft:cobblestone", 2, 64).unwrap());
        data.slots[1] = Some(ItemStack::try_new("minecraft:stick", 2, 64).unwrap());
        data.cooking_total_time = 200;

        for tick in 1..=200 {
            let out = step_furnace(&mut data, Some(&recipes), &items);
            if tick < 200 {
                assert!(!out.finished_item, "finished early at tick {tick}");
            } else {
                assert!(out.finished_item, "must finish on exact tick 200");
                assert_eq!(data.lit_time_remaining, 1);
            }
        }
        assert_eq!(data.slots[0].as_ref().map(ItemStack::count), Some(1));
        assert_eq!(data.slots[1], None);
        assert_eq!(
            data.slots[2].as_ref().map(|s| (s.item(), s.count())),
            Some(("minecraft:stone", 1))
        );
        // Tick 201: flame goes out.
        let out = step_furnace(&mut data, Some(&recipes), &items);
        assert_eq!(out.lit_changed, Some(false));
        assert_eq!(data.lit_time_remaining, 0);
    }

    #[test]
    fn fuel_runout_cools_progress_by_two_per_tick() {
        let recipes = test_recipes();
        let items = ItemTable::default();
        let mut data = FurnaceData::empty(FurnaceKind::Furnace);
        data.slots[0] = Some(ItemStack::try_new("minecraft:cobblestone", 1, 64).unwrap());
        data.slots[1] = Some(ItemStack::try_new("minecraft:stick", 1, 64).unwrap());
        data.cooking_total_time = 200;

        for _ in 0..100 {
            step_furnace(&mut data, Some(&recipes), &items);
        }
        assert_eq!(data.lit_time_remaining, 1);
        assert_eq!(data.cooking_time_spent, 100);

        // Tick 101: lit hits 0 and progress cools down 100 -> 98.
        step_furnace(&mut data, Some(&recipes), &items);
        assert_eq!(data.lit_time_remaining, 0);
        assert_eq!(data.cooking_time_spent, 98);
        step_furnace(&mut data, Some(&recipes), &items);
        assert_eq!(data.cooking_time_spent, 96);
    }

    #[test]
    fn lava_bucket_leaves_bucket_and_wet_sponge_fills_water_bucket() {
        let recipes = test_recipes();
        let items = ItemTable::default();
        let mut data = FurnaceData::empty(FurnaceKind::Furnace);
        data.slots[0] = Some(ItemStack::try_new("minecraft:wet_sponge", 1, 64).unwrap());
        data.slots[1] = Some(ItemStack::try_new("minecraft:lava_bucket", 1, 1).unwrap());
        data.cooking_total_time = 200;

        step_furnace(&mut data, Some(&recipes), &items);
        assert_eq!(data.lit_total_time, 20_000);
        assert_eq!(
            data.slots[1].as_ref().map(|s| (s.item(), s.count())),
            Some(("minecraft:bucket", 1))
        );

        for _ in 1..200 {
            step_furnace(&mut data, Some(&recipes), &items);
        }
        assert_eq!(
            data.slots[1].as_ref().map(|s| (s.item(), s.count())),
            Some(("minecraft:water_bucket", 1))
        );
        assert_eq!(
            data.slots[2].as_ref().map(|s| (s.item(), s.count())),
            Some(("minecraft:sponge", 1))
        );
    }

    #[test]
    fn blast_furnace_and_smoker_finish_on_exact_tick_100() {
        let recipes = test_recipes();
        let items = ItemTable::default();
        for (kind, inp, expected_out) in [
            (
                FurnaceKind::Blasting,
                "minecraft:raw_iron",
                "minecraft:iron_ingot",
            ),
            (
                FurnaceKind::Smoking,
                "minecraft:potato",
                "minecraft:baked_potato",
            ),
        ] {
            let mut data = FurnaceData::empty(kind);
            data.slots[0] = Some(ItemStack::try_new(inp, 1, 64).unwrap());
            data.slots[1] = Some(ItemStack::try_new("minecraft:coal", 1, 64).unwrap());
            data.cooking_total_time = 100;
            for tick in 1..=100 {
                let out = step_furnace(&mut data, Some(&recipes), &items);
                assert_eq!(out.finished_item, tick == 100, "{kind:?} tick {tick}");
            }
            assert_eq!(data.lit_total_time, 800);
            assert_eq!(
                data.slots[2].as_ref().map(ItemStack::item),
                Some(expected_out)
            );
        }
    }
}
