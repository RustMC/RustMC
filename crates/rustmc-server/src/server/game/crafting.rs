//! Crafting grid click semantics (2x2 player inventory and 3x3 helper) and
//! minimal join-time recipe book packets.
//!
//! Why: taking from a crafting output slot differs from ordinary take-only
//! slots (right-click and `Q` take the whole craft, `Ctrl+Q` and shift-click
//! craft repeatedly, number/off-hand keys require an empty target slot, and
//! every craft consumes one item per grid slot while placing remainders into
//! the vacated grid slot or player inventory).
//! Done: live output preview on every grid change; taking results by left
//! click, right click, shift-click (including partial-fit overflow throw),
//! number keys, off-hand key, `Q`, and `Ctrl+Q`; creative copy and double-click
//! matching official 26.3; crafting remainders; empty join-time recipe book
//! packets (`update_recipes`, `recipe_book_settings`, `recipe_book_add`);
//! `Game::craft_3x3` and `apply_crafting_click` reusable for a 3x3 crafting
//! table window.
//! Not done: populating the client's recipe book with unlocked recipes or
//! handling `place_recipe` auto-fill.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Update Recipes,
//! Recipe Book Settings, Recipe Book Add, Click Container), and live click
//! comparisons against the official 26.3 server (`docs/PROVENANCE.md`).

use super::Game;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::net::framing::Packet;
use crate::recipes::{CraftMatch, Recipes};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::items::ItemTable;
use crate::world::container::{Click, Drag, OFF_HAND_BUTTON, PLAYER_STORAGE, Window};

/// Crafting output slot index in both the player inventory and crafting table windows.
pub(super) const OUTPUT_SLOT: usize = 0;
/// Number of hotbar slots at the end of `PLAYER_STORAGE`.
const HOTBAR_SLOTS: usize = 9;
/// Upper bound on shift-click / `Ctrl+Q` crafting iterations in one click
/// (every grid stack holds at most 99 items).
const MAX_REPEAT_CRAFTS: usize = 99;

/// Layout parameters of a crafting grid inside a [`Window`].
#[derive(Debug, Clone, Copy)]
pub(super) struct CraftingGrid {
    pub width: usize,
    pub height: usize,
    pub grid_start: usize,
    pub storage_start: usize,
    pub off_hand_slot: Option<usize>,
}

impl CraftingGrid {
    /// The 2x2 grid in the player inventory window (`0` output, `1..5` grid,
    /// `9..45` storage, `45` off hand).
    pub const PLAYER_2X2: Self = Self {
        width: 2,
        height: 2,
        grid_start: 1,
        storage_start: 9,
        off_hand_slot: Some(45),
    };

    fn grid_end(self) -> usize {
        self.grid_start + self.width * self.height
    }
}

/// Applies one container click on a crafting window (2x2 or 3x3), handling
/// output-slot taking rules and refreshing slot `0` whenever the grid changes.
pub(super) fn apply_crafting_click(
    window: &mut Window<'_>,
    click: Click,
    drag: &mut Drag,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) {
    const PICK_UP: u32 = 0;
    const SHIFT: u32 = 1;
    const SWAP: u32 = 2;
    const THROW: u32 = 4;

    let on_output = click.slot == OUTPUT_SLOT as i16 && drag.is_idle();
    let handled = if on_output {
        match (click.mode, click.button) {
            (PICK_UP, 0 | 1) => {
                take_to_cursor(window, layout, recipes, items);
                true
            }
            (SHIFT, 0 | 1) => {
                take_shift(window, layout, recipes, items);
                true
            }
            (SWAP, 0..=8) => {
                let hotbar_start = layout.storage_start + PLAYER_STORAGE - HOTBAR_SLOTS;
                take_to_slot(
                    window,
                    Some(hotbar_start + click.button as usize),
                    layout,
                    recipes,
                    items,
                );
                true
            }
            (SWAP, OFF_HAND_BUTTON) => {
                take_to_slot(window, layout.off_hand_slot, layout, recipes, items);
                true
            }
            (THROW, 0 | 1) if window.cursor.is_none() => {
                take_throw(window, click.button == 1, layout, recipes, items);
                true
            }
            _ => false,
        }
    } else {
        false
    };

    if !handled {
        window.click(click, drag);
    }
    refresh_output(window, layout, recipes, items);
}

/// Evaluates the current crafting grid and stores the preview stack in slot `0`.
pub(super) fn refresh_output(
    window: &mut Window<'_>,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) {
    let output = current_match(window, layout, recipes, items).map(|m| m.result);
    if let Some(slot) = window.slots.get_mut(OUTPUT_SLOT) {
        *slot = output;
    }
}

fn current_match(
    window: &Window<'_>,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) -> Option<CraftMatch> {
    let recipes = recipes?;
    let grid = window.slots.get(layout.grid_start..layout.grid_end())?;
    recipes.craft(layout.width, layout.height, grid, items)
}

/// Left or right click on slot 0: takes the whole crafted stack onto an empty
/// cursor, or adds it to a matching cursor stack if it fits.
fn take_to_cursor(
    window: &mut Window<'_>,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) {
    let Some(matched) = current_match(window, layout, recipes, items) else {
        return;
    };
    match &mut window.cursor {
        None => {
            window.cursor = Some(matched.result);
            consume_ingredients(window, layout, &matched.remaining);
        }
        Some(cursor) => {
            if cursor.can_stack_with(&matched.result)
                && cursor.count().saturating_add(matched.result.count()) <= cursor.max_stack()
            {
                cursor.add(matched.result.count());
                consume_ingredients(window, layout, &matched.remaining);
            }
        }
    }
}

/// Number key (`0..=8`) or off-hand key (`40`) on slot 0: moves the whole
/// crafted stack into the target slot only if it is empty.
fn take_to_slot(
    window: &mut Window<'_>,
    target: Option<usize>,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) {
    let Some(matched) = current_match(window, layout, recipes, items) else {
        return;
    };
    let target_slot = match target {
        Some(idx) => match window.slots.get_mut(idx) {
            Some(slot) => slot,
            None => return,
        },
        None => &mut window.hidden_off_hand,
    };
    if target_slot.is_some() {
        return;
    }
    *target_slot = Some(matched.result);
    consume_ingredients(window, layout, &matched.remaining);
}

/// Drop key (`Q` = 1 craft, `Ctrl+Q` = all possible crafts of the same result)
/// on slot 0 while the cursor is empty.
fn take_throw(
    window: &mut Window<'_>,
    all: bool,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) {
    let Some(first) = current_match(window, layout, recipes, items) else {
        return;
    };
    let expected = first.result.clone();
    window.thrown.push(first.result);
    consume_ingredients(window, layout, &first.remaining);
    if !all {
        return;
    }
    for _ in 1..MAX_REPEAT_CRAFTS {
        let Some(next) = current_match(window, layout, recipes, items) else {
            break;
        };
        if !next.result.can_stack_with(&expected) {
            break;
        }
        window.thrown.push(next.result);
        consume_ingredients(window, layout, &next.remaining);
    }
}

/// Shift-click on slot 0: crafts repeatedly while the same result fits into
/// player storage (filled backwards: hotbar 44..36, then main 35..9). If part
/// of a crafted stack fits, the craft still succeeds and the overflow is thrown.
fn take_shift(
    window: &mut Window<'_>,
    layout: CraftingGrid,
    recipes: Option<&Recipes>,
    items: &ItemTable,
) {
    let Some(first) = current_match(window, layout, recipes, items) else {
        return;
    };
    let expected = first.result.clone();
    for _ in 0..MAX_REPEAT_CRAFTS {
        let Some(matched) = current_match(window, layout, recipes, items) else {
            break;
        };
        if !matched.result.can_stack_with(&expected) {
            break;
        }
        let original_count = matched.result.count();
        let rest = insert_storage_backwards(window, layout.storage_start, matched.result);
        let left = rest.as_ref().map_or(0, ItemStack::count);
        if left == original_count {
            break;
        }
        consume_ingredients(window, layout, &matched.remaining);
        if let Some(overflow) = rest {
            window.thrown.push(overflow);
        }
    }
}

/// Consumes one item from every non-empty grid slot and places any remainder
/// back into that slot if now empty, otherwise into player inventory (hotbar
/// first, then main inventory), or throws it if full.
fn consume_ingredients(
    window: &mut Window<'_>,
    layout: CraftingGrid,
    remaining: &[Option<ItemStack>],
) {
    for (offset, remainder) in remaining.iter().enumerate() {
        let slot_idx = layout.grid_start + offset;
        let Some(slot) = window.slots.get_mut(slot_idx) else {
            continue;
        };
        if let Some(stack) = slot.take()
            && let Ok((_, rest)) = stack.split(1)
        {
            *slot = rest;
        }
        if let Some(rem) = remainder {
            if slot.is_none() {
                *slot = Some(rem.clone());
            } else if let Some(overflow) =
                insert_storage_hotbar_first(window, layout.storage_start, rem.clone())
            {
                window.thrown.push(overflow);
            }
        }
    }
}

/// Inserts `stack` into player storage (`storage_start..storage_start + 36`)
/// backwards (hotbar right-to-left, then main inventory bottom-right to
/// top-left), topping up matching stacks before using empty slots.
fn insert_storage_backwards(
    window: &mut Window<'_>,
    storage_start: usize,
    mut stack: ItemStack,
) -> Option<ItemStack> {
    let storage_end = storage_start + PLAYER_STORAGE;
    for empty_pass in [false, true] {
        for idx in (storage_start..storage_end).rev() {
            let Some(slot) = window.slots.get_mut(idx) else {
                continue;
            };
            match slot {
                Some(existing) if !empty_pass && existing.can_stack_with(&stack) => {
                    let overflow = existing.add(stack.count());
                    if overflow == 0 {
                        return None;
                    }
                    if let Ok((rest, _)) = stack.split(overflow) {
                        stack = rest;
                    } else {
                        return None;
                    }
                }
                None if empty_pass => {
                    *slot = Some(stack);
                    return None;
                }
                _ => {}
            }
        }
    }
    Some(stack)
}

/// Inserts `stack` into player storage hotbar-first (`hotbar` 0..9, then `main`
/// 0..27), matching `PlayerInventory::grant_item` order used for crafting
/// remainders when the grid slot is still occupied.
fn insert_storage_hotbar_first(
    window: &mut Window<'_>,
    storage_start: usize,
    mut stack: ItemStack,
) -> Option<ItemStack> {
    let main_end = storage_start + PLAYER_STORAGE - HOTBAR_SLOTS;
    let hotbar_end = storage_start + PLAYER_STORAGE;
    for empty_pass in [false, true] {
        for idx in (main_end..hotbar_end).chain(storage_start..main_end) {
            let Some(slot) = window.slots.get_mut(idx) else {
                continue;
            };
            match slot {
                Some(existing) if !empty_pass && existing.can_stack_with(&stack) => {
                    let overflow = existing.add(stack.count());
                    if overflow == 0 {
                        return None;
                    }
                    if let Ok((rest, _)) = stack.split(overflow) {
                        stack = rest;
                    } else {
                        return None;
                    }
                }
                None if empty_pass => {
                    *slot = Some(stack);
                    return None;
                }
                _ => {}
            }
        }
    }
    Some(stack)
}

/// The three minimal recipe-book packets sent on join so a vanilla 26.3 client
/// initializes its recipe book cleanly without errors or disconnects.
pub(super) fn join_recipe_book_packets() -> [Packet; 3] {
    [
        // Update Recipes: 0 property sets, 0 stonecutter recipes.
        Packet {
            id: clientbound::UPDATE_RECIPES,
            body: vec![0, 0],
        },
        // Recipe Book Settings: 4 tabs (crafting, furnace, blast furnace,
        // smoker), all closed and unfiltered (8 false booleans).
        Packet {
            id: clientbound::RECIPE_BOOK_SETTINGS,
            body: vec![0; 8],
        },
        // Recipe Book Add: 0 entries, replace = true.
        Packet {
            id: clientbound::RECIPE_BOOK_ADD,
            body: vec![0, 1],
        },
    ]
}

impl Game {
    /// Sends the minimal recipe-book initialization packets to a joining player.
    pub(super) fn send_recipe_book(&self, id: ConnectionId) {
        let Some(player) = self.players.get(&id) else {
            return;
        };
        for packet in join_recipe_book_packets() {
            player.handle.send(Outgoing::Packet(packet));
        }
    }

    /// Puts a stack into the 2x2 grid, as a player in Creative may, and shows
    /// the new result.
    pub(super) fn set_grid_slot(
        &mut self,
        id: ConnectionId,
        slot: usize,
        stack: Option<ItemStack>,
    ) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        let Some(place) = player.held.grid.get_mut(slot) else {
            return;
        };
        *place = stack;
        let output = self
            .recipes
            .as_ref()
            .and_then(|recipes| recipes.craft_2x2(&player.held.grid, &self.items))
            .map(|matched| matched.result);
        if player.held.output != output {
            player.held.output.clone_from(&output);
            player.send_window_slot(
                OUTPUT_SLOT as i16,
                output.as_ref(),
                &self.ids,
                &self.dynamic_ids,
            );
        }
    }

    /// Evaluates a 3x3 crafting table grid against the server's loaded recipes
    /// and item table. Provided as the single entry point for the crafting
    /// table window.
    #[must_use]
    pub fn craft_3x3(&self, grid: &[Option<ItemStack>; 9]) -> Option<CraftMatch> {
        self.recipes.as_ref()?.craft_3x3(grid, &self.items)
    }
}
