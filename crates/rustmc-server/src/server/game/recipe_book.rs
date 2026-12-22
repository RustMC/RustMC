//! Recipe book sync (`Recipe Book Add`, `Recipe Book Settings`, `Place Ghost
//! Recipe`) and server-side `Place Recipe` auto-fill for both the 2x2 player
//! inventory grid and the 3x3 crafting table window.
//!
//! Why: a player using a crafting table or inventory recipe book expects the
//! book to list crafting recipes and clicking a recipe to fill the grid (or
//! show a ghost outline when ingredients are missing) without losing items.
//! Done: sending all shaped and shapeless crafting recipes in `Recipe Book Add`
//! on join; storing `Recipe Book Change Settings`; acknowledging `Recipe Book
//! Seen Recipe`; handling `Place Recipe` (single craft, +1 stacking on repeat
//! click, shift-click max crafts, shaped centering in 3x3 and 2x2, safe grid
//! clear without dropping items when inventory is full, and `Place Ghost Recipe`
//! when ingredients are missing).
//! TODO: per-player progressive recipe unlocking / advancements (all crafting
//! recipes are unlocked on join), smelting/blasting/smoking book tabs.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Recipe Book Add,
//! Recipe Book Settings, Place Recipe, Place Ghost Recipe, Recipe Book Change
//! Settings, Recipe Book Seen Recipe); exact 26.3 wire bytes for `SlotDisplay`
//! (`HolderSet` tag/item lists, `ItemStack` field order), shaped grid
//! centering, repeat-click +1 stacking, and ghost responses were measured
//! against the official Java 26.3 server (`docs/PROVENANCE.md`).

use super::crafting::{CraftingGrid, OUTPUT_SLOT};
use super::windows::{OpenKind, OpenWindow};
use super::{Game, reason};
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::java_wire::{put_string, put_varint, read_varint};
use crate::net::framing::Packet;
use crate::protocol::ids::{ProtocolIds, RECIPE_BOOK_CATEGORY, RECIPE_DISPLAY, SLOT_DISPLAY};
use crate::recipes::{BookRecipe, BookRecipeKind, Ingredient, Recipes};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::GameMode;
use crate::world::container::PLAYER_STORAGE;
use crate::world::inventory::PlayerInventory;

/// Crafting station icon for crafting recipes.
const CRAFTING_TABLE_ITEM: &str = "minecraft:crafting_table";
/// Number of recipe book tabs (`crafting`, `furnace`, `blast_furnace`, `smoker`).
const BOOK_TABS: usize = 4;
/// Most crafts one Place Recipe with shift fills the grid for: the largest
/// `max_stack_size` in the 26.3 item reports (see `server/items.rs`), since no
/// grid slot holds more.
const MAX_PLACE_CRAFTS: u16 = 64;

/// Per-player recipe book open/filter toggle state for the 4 tabs.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct RecipeBookSettings {
    pub tabs: [(bool, bool); BOOK_TABS],
}

impl RecipeBookSettings {
    pub(super) fn packet(&self) -> Packet {
        let mut body = Vec::with_capacity(BOOK_TABS * 2);
        for (open, filtering) in self.tabs {
            body.push(u8::from(open));
            body.push(u8::from(filtering));
        }
        Packet {
            id: clientbound::RECIPE_BOOK_SETTINGS,
            body,
        }
    }
}

/// Encodes an ingredient as a 26.3 `HolderSet<Item>`:
/// `0 + tag_name` when sourced from a single `#tag`, or `(len + 1) + item_ids`.
fn encode_holder_set(ingredient: &Ingredient, ids: &ProtocolIds, out: &mut Vec<u8>) -> bool {
    if let Some(tag) = ingredient.tag() {
        put_varint(0, out);
        put_string(tag, out);
        return true;
    }
    let mut item_ids: Vec<u32> = ingredient
        .iter()
        .filter_map(|name| ids.item_id(name))
        .collect();
    if item_ids.is_empty() {
        return false;
    }
    item_ids.sort_unstable();
    put_varint((item_ids.len() + 1) as u32, out);
    for id in item_ids {
        put_varint(id, out);
    }
    true
}

/// Encodes one ingredient `SlotDisplay` (`minecraft:tag` and a `HolderSet`).
fn encode_ingredient_slot_display(
    ingredient: &Ingredient,
    ids: &ProtocolIds,
    out: &mut Vec<u8>,
) -> bool {
    let Some(tag) = ids.recipe_book_id(SLOT_DISPLAY, "minecraft:tag") else {
        return false;
    };
    put_varint(tag, out);
    encode_holder_set(ingredient, ids, out)
}

/// Encodes a `RecipeDisplay` for `recipe` (used by both `Recipe Book Add` and
/// `Place Ghost Recipe`).
fn encode_recipe_display(recipe: &BookRecipe<'_>, ids: &ProtocolIds, out: &mut Vec<u8>) -> bool {
    let Some(result_id) = ids.item_id(&recipe.result.id) else {
        return false;
    };
    let Some(station_id) = ids.item_id(CRAFTING_TABLE_ITEM) else {
        return false;
    };
    let slot = |name: &str| ids.recipe_book_id(SLOT_DISPLAY, name);
    let (Some(empty), Some(item), Some(item_stack)) = (
        slot("minecraft:empty"),
        slot("minecraft:item"),
        slot("minecraft:item_stack"),
    ) else {
        return false;
    };
    let display = |name: &str| ids.recipe_book_id(RECIPE_DISPLAY, name);
    let (Some(shaped), Some(shapeless)) = (
        display("minecraft:crafting_shaped"),
        display("minecraft:crafting_shapeless"),
    ) else {
        return false;
    };
    match recipe.kind {
        BookRecipeKind::Shaped {
            width,
            height,
            cells,
        } => {
            put_varint(shaped, out);
            put_varint(width as u32, out);
            put_varint(height as u32, out);
            put_varint(cells.len() as u32, out);
            for cell in cells {
                match cell {
                    None => put_varint(empty, out),
                    Some(ing) => {
                        if !encode_ingredient_slot_display(ing, ids, out) {
                            return false;
                        }
                    }
                }
            }
        }
        BookRecipeKind::Shapeless { ingredients } => {
            put_varint(shapeless, out);
            put_varint(ingredients.len() as u32, out);
            for ing in ingredients {
                if !encode_ingredient_slot_display(ing, ids, out) {
                    return false;
                }
            }
        }
    }
    // Result: SlotDisplay::ItemStack (item_id, count, 0 added, 0 removed).
    put_varint(item_stack, out);
    put_varint(result_id, out);
    put_varint(u32::from(recipe.result.count), out);
    put_varint(0, out);
    put_varint(0, out);
    // Crafting station: SlotDisplay::Item(crafting_table).
    put_varint(item, out);
    put_varint(station_id, out);
    true
}

/// Builds the join-time `Recipe Book Add` packet containing all loaded crafting
/// recipes (with `replace = true` and `flags = 0`).
pub(super) fn recipe_book_add_packet(recipes: Option<&Recipes>, ids: &ProtocolIds) -> Packet {
    let Some(recipes) = recipes else {
        return Packet {
            id: clientbound::RECIPE_BOOK_ADD,
            body: vec![0, 1],
        };
    };
    let mut entries_bytes = Vec::new();
    let mut count: u32 = 0;
    for recipe in recipes.book_recipes() {
        let Some(category) = ids.recipe_book_id(RECIPE_BOOK_CATEGORY, &recipe.category) else {
            crate::server::log::event(
                "recipe_book_skipped",
                &[
                    ("category", &recipe.category),
                    ("reason", &"not in the registries"),
                ],
            );
            continue;
        };
        let start = entries_bytes.len();
        put_varint(recipe.display_id, &mut entries_bytes);
        if !encode_recipe_display(&recipe, ids, &mut entries_bytes) {
            entries_bytes.truncate(start);
            continue;
        }
        put_varint(recipe.group_id, &mut entries_bytes);
        put_varint(category, &mut entries_bytes);
        // Optional crafting requirements: present = true.
        entries_bytes.push(1);
        let ok = match recipe.kind {
            BookRecipeKind::Shaped { cells, .. } => {
                let req_count = cells.iter().filter(|c| c.is_some()).count();
                put_varint(req_count as u32, &mut entries_bytes);
                cells
                    .iter()
                    .flatten()
                    .all(|ing| encode_holder_set(ing, ids, &mut entries_bytes))
            }
            BookRecipeKind::Shapeless { ingredients } => {
                put_varint(ingredients.len() as u32, &mut entries_bytes);
                ingredients
                    .iter()
                    .all(|ing| encode_holder_set(ing, ids, &mut entries_bytes))
            }
        };
        if !ok {
            entries_bytes.truncate(start);
            continue;
        }
        // Flags: 0 (no toast notification on join).
        entries_bytes.push(0);
        count += 1;
    }

    let mut body = Vec::with_capacity(entries_bytes.len() + 8);
    put_varint(count, &mut body);
    body.extend(entries_bytes);
    body.push(1); // replace = true
    Packet {
        id: clientbound::RECIPE_BOOK_ADD,
        body,
    }
}

/// Builds a clientbound `Place Ghost Recipe` packet.
fn place_ghost_recipe_packet(
    window_id: u32,
    recipe: &BookRecipe<'_>,
    ids: &ProtocolIds,
) -> Option<Packet> {
    let mut body = Vec::new();
    put_varint(window_id, &mut body);
    if !encode_recipe_display(recipe, ids, &mut body) {
        return None;
    }
    Some(Packet {
        id: clientbound::PLACE_GHOST_RECIPE,
        body,
    })
}

/// Maps a recipe's required ingredients to target cell indices (`0..gw*gh`)
/// inside a crafting grid of size `(gw, gh)`.
///
/// Shaped recipes are centered with integer division `(gh - rh) / 2` and
/// `(gw - rw) / 2`, matching official 26.3 measurements. Shapeless recipes
/// fill cells `0..ingredients.len()`.
fn recipe_targets<'a>(
    recipe: &'a BookRecipe<'a>,
    gw: usize,
    gh: usize,
) -> Option<Vec<(usize, &'a Ingredient)>> {
    match recipe.kind {
        BookRecipeKind::Shaped {
            width,
            height,
            cells,
        } => {
            if width > gw || height > gh {
                return None;
            }
            let row_off = (gh - height) / 2;
            let col_off = (gw - width) / 2;
            let mut out = Vec::new();
            for r in 0..height {
                for c in 0..width {
                    if let Some(ing) = &cells[r * width + c] {
                        let grid_idx = (row_off + r) * gw + (col_off + c);
                        out.push((grid_idx, ing));
                    }
                }
            }
            Some(out)
        }
        BookRecipeKind::Shapeless { ingredients } => {
            if ingredients.len() > gw * gh {
                return None;
            }
            Some(ingredients.iter().enumerate().collect())
        }
    }
}

/// Checks if `grid` already matches `targets` in every cell (and is empty in
/// all other cells), returning the smallest stack count across the filled cells.
fn current_grid_match_min(
    grid: &[Option<ItemStack>],
    targets: &[(usize, &Ingredient)],
) -> Option<u16> {
    let mut min_count = u16::MAX;
    for (idx, slot) in grid.iter().enumerate() {
        let expected = targets.iter().find(|(t, _)| *t == idx).map(|(_, i)| *i);
        match (expected, slot) {
            (Some(ing), Some(stack))
                if ing.matches(stack.item()) && stack.components().is_empty() =>
            {
                min_count = min_count.min(stack.count());
            }
            (None, None) => {}
            _ => return None,
        }
    }
    (min_count != u16::MAX).then_some(min_count)
}

/// Tries to return every stack in `grid` into a copy of `inventory`. Returns
/// `None` if any item would not fit (so nothing is ever dropped or lost).
fn clear_grid_into(
    inventory: &PlayerInventory,
    grid: &[Option<ItemStack>],
) -> Option<PlayerInventory> {
    let mut next = inventory.clone();
    for stack in grid.iter().flatten() {
        match next.return_item(stack.clone()) {
            Ok(0) => {}
            _ => return None,
        }
    }
    Some(next)
}

/// Attempts to withdraw `crafts` matching items for every `(cell_idx, ingredient)`
/// from `inventory` (slots `0..36`, skipping items with non-empty components),
/// returning the updated inventory and populated grid.
fn try_fill_grid(
    inventory: &PlayerInventory,
    grid_len: usize,
    targets: &[(usize, &Ingredient)],
    crafts: u16,
) -> Option<(PlayerInventory, Vec<Option<ItemStack>>)> {
    if crafts == 0 {
        return None;
    }
    let mut working = inventory.clone();
    let mut grid = vec![None; grid_len];
    for &(cell_idx, ing) in targets {
        let chosen = pick_item_for_ingredient(&working, ing, crafts)?;
        let taken = take_from_inventory(&mut working, &chosen, crafts)?;
        grid[cell_idx] = Some(taken);
    }
    Some((working, grid))
}

/// Finds the first item name in `0..36` matching `ing` that has no extra
/// components, supports `max_stack >= crafts`, and has total count `>= crafts`.
fn pick_item_for_ingredient(
    inv: &PlayerInventory,
    ing: &Ingredient,
    crafts: u16,
) -> Option<String> {
    for slot in inv.slots().iter().flatten() {
        if !slot.components().is_empty() || !ing.matches(slot.item()) || slot.max_stack() < crafts {
            continue;
        }
        let total: u32 = inv
            .slots()
            .iter()
            .flatten()
            .filter(|s| s.item() == slot.item() && s.components().is_empty())
            .map(|s| u32::from(s.count()))
            .sum();
        if total >= u32::from(crafts) {
            return Some(slot.item().to_owned());
        }
    }
    None
}

/// Removes `count` plain items named `item` from `inv` slots `0..36`, returning
/// the combined stack.
fn take_from_inventory(inv: &mut PlayerInventory, item: &str, count: u16) -> Option<ItemStack> {
    let mut remaining = count;
    let mut collected: Option<ItemStack> = None;
    for idx in 0..PLAYER_STORAGE as u8 {
        if remaining == 0 {
            break;
        }
        let Some(existing) = inv.get_slot(idx) else {
            continue;
        };
        if existing.item() != item || !existing.components().is_empty() {
            continue;
        }
        let take_n = remaining.min(existing.count());
        let taken = inv.consume(idx, take_n).ok()?;
        remaining -= take_n;
        match &mut collected {
            None => collected = Some(taken),
            Some(acc) => {
                acc.add(taken.count());
            }
        }
    }
    (remaining == 0).then_some(collected).flatten()
}

/// Finds the highest `crafts` in `1..=MAX_PLACE_CRAFTS` that `try_fill_grid`
/// can satisfy from `cleared_inv`.
fn max_fill_grid(
    cleared_inv: &PlayerInventory,
    grid_len: usize,
    targets: &[(usize, &Ingredient)],
) -> Option<(PlayerInventory, Vec<Option<ItemStack>>)> {
    let mut best = try_fill_grid(cleared_inv, grid_len, targets, 1)?;
    let mut lo: u16 = 2;
    let mut hi: u16 = MAX_PLACE_CRAFTS;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        if let Some(res) = try_fill_grid(cleared_inv, grid_len, targets, mid) {
            best = res;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    Some(best)
}

impl Game {
    /// Serverbound `Recipe Book Change Settings`: stores the client's open and
    /// filtering flags for one tab.
    pub(super) fn recipe_book_change_settings(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let (tab, n) = read_varint(body).ok().flatten().ok_or(reason::BAD_PACKET)?;
        let rest = body.get(n..).ok_or(reason::BAD_PACKET)?;
        let &[open, filtering] = rest else {
            return Err(reason::BAD_PACKET);
        };
        if open > 1 || filtering > 1 || (tab as usize) >= BOOK_TABS {
            return Err(reason::BAD_PACKET);
        }
        if let Some(player) = self.players.get_mut(&id) {
            player.recipe_book.tabs[tab as usize] = (open == 1, filtering == 1);
        }
        Ok(())
    }

    /// Serverbound `Recipe Book Seen Recipe`: validates framing and acknowledges.
    pub(super) fn recipe_book_seen_recipe(
        &mut self,
        _id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let (_, n) = read_varint(body).ok().flatten().ok_or(reason::BAD_PACKET)?;
        if n != body.len() {
            return Err(reason::BAD_PACKET);
        }
        Ok(())
    }

    /// Serverbound `Place Recipe`: auto-fills the 2x2 inventory grid or an open
    /// 3x3 crafting table grid from the player's inventory.
    pub(super) fn place_recipe(
        &mut self,
        id: ConnectionId,
        body: &[u8],
    ) -> Result<(), &'static str> {
        let (window_id, n1) = read_varint(body).ok().flatten().ok_or(reason::BAD_PACKET)?;
        let rest = body.get(n1..).ok_or(reason::BAD_PACKET)?;
        let (display_id, n2) = read_varint(rest).ok().flatten().ok_or(reason::BAD_PACKET)?;
        let &[max_flag] = rest.get(n2..).ok_or(reason::BAD_PACKET)? else {
            return Err(reason::BAD_PACKET);
        };
        if max_flag > 1 {
            return Err(reason::BAD_PACKET);
        }
        let use_max = max_flag == 1;

        let Some(player) = self.players.get(&id) else {
            return Ok(());
        };
        if player.health.dead || player.game_mode == GameMode::Spectator {
            return Ok(());
        }

        // Determine whether this targets window 0 (2x2) or an open crafting table (3x3).
        let is_table = if window_id == 0 {
            if player.open_window.is_some() {
                return Ok(());
            }
            false
        } else {
            matches!(
                &player.open_window,
                Some(OpenWindow {
                    window_id: open_id,
                    kind: OpenKind::CraftingTable(_),
                    ..
                }) if *open_id == window_id
            )
        };
        if window_id != 0 && !is_table {
            return Ok(());
        }

        let Some(recipes) = &self.recipes else {
            return Ok(());
        };
        let Some(recipe) = recipes.book_recipe(display_id) else {
            return Ok(());
        };

        let layout = if is_table {
            CraftingGrid::TABLE_3X3
        } else {
            CraftingGrid::PLAYER_2X2
        };
        let Some(targets) = recipe_targets(&recipe, layout.width, layout.height) else {
            return Ok(());
        };
        let grid_len = layout.width * layout.height;

        let current_grid: Vec<Option<ItemStack>> = if is_table {
            let Some(OpenWindow {
                kind: OpenKind::CraftingTable(table),
                ..
            }) = &player.open_window
            else {
                return Ok(());
            };
            table.grid.to_vec()
        } else {
            player.held.grid.to_vec()
        };

        let existing_min = current_grid_match_min(&current_grid, &targets);
        let Some(cleared_inv) = clear_grid_into(&player.inventory, &current_grid) else {
            // Inventory has no room to clear the existing grid; leave untouched.
            return Ok(());
        };

        let placement = if use_max {
            max_fill_grid(&cleared_inv, grid_len, &targets)
        } else if let Some(prev) = existing_min {
            try_fill_grid(&cleared_inv, grid_len, &targets, prev.saturating_add(1))
                .or_else(|| try_fill_grid(&cleared_inv, grid_len, &targets, prev))
        } else {
            try_fill_grid(&cleared_inv, grid_len, &targets, 1)
        };

        let (final_inv, final_grid, placed) = match placement {
            Some((inv, grid)) => (inv, grid, true),
            None => (cleared_inv, vec![None; grid_len], false),
        };

        let output = recipes
            .craft(layout.width, layout.height, &final_grid, &self.items)
            .map(|m| m.result);
        let ghost_packet = if placed {
            None
        } else {
            place_ghost_recipe_packet(window_id, &recipe, &self.ids)
        };

        if let Some(player) = self.players.get_mut(&id) {
            player.inventory = final_inv;
            player.recorded.forget_revision();
            if is_table {
                if let Some(OpenWindow {
                    kind: OpenKind::CraftingTable(table),
                    ..
                }) = &mut player.open_window
                {
                    table.output = output;
                    for (dst, src) in table.grid.iter_mut().zip(final_grid) {
                        *dst = src;
                    }
                }
            } else {
                player.held.output = output;
                for (dst, src) in player.held.grid.iter_mut().zip(final_grid) {
                    *dst = src;
                }
            }
        }

        if is_table {
            self.resync_open_window(id);
        } else {
            self.send_inventory(id);
            if let Some(player) = self.players.get_mut(&id) {
                let out = player.held.output.clone();
                player.send_window_slot(
                    OUTPUT_SLOT as i16,
                    out.as_ref(),
                    &self.ids,
                    &self.dynamic_ids,
                );
            }
        }

        if let Some(ghost) = ghost_packet
            && let Some(player) = self.players.get(&id)
        {
            player.handle.send(Outgoing::Packet(ghost));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::ItemComponents;
    use crate::recipes::{ResultSpec, ShapedRecipe};

    fn test_book_shaped(
        width: usize,
        height: usize,
        cells: Vec<Option<Ingredient>>,
    ) -> ShapedRecipe {
        let non_empty = cells.iter().filter(|c| c.is_some()).count();
        ShapedRecipe {
            name: "minecraft:test".to_owned(),
            width,
            height,
            non_empty,
            cells,
            result: ResultSpec {
                id: "minecraft:torch".to_owned(),
                count: 4,
                components: ItemComponents::new(),
            },
            category: "minecraft:crafting_misc".to_owned(),
            group: None,
        }
    }

    #[test]
    fn recipe_book_settings_packet_has_eight_bool_bytes() {
        let mut settings = RecipeBookSettings::default();
        settings.tabs[0] = (true, true);
        settings.tabs[2] = (false, true);
        let pkt = settings.packet();
        assert_eq!(pkt.id, clientbound::RECIPE_BOOK_SETTINGS);
        assert_eq!(pkt.body, vec![1, 1, 0, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn empty_cells_stay_empty_and_shapes_too_wide_for_the_grid_find_no_place() {
        let mut recipes = Recipes::default();
        // 1x2 vertical recipe (like torch / stick): centered at cols 1 -> indices 1, 4 (slots 2, 5) in 3x3
        // and indices 0, 2 (slots 1, 3) in 2x2.
        let mut r = test_book_shaped(1, 2, vec![None, None]);
        let res = ResultSpec {
            id: "minecraft:torch".to_owned(),
            count: 4,
            components: ItemComponents::new(),
        };
        // Build via Recipes::book_recipes using an actual JSON-less recipe test helper:
        recipes.shaped.push(r.clone());
        recipes.build_indices();
        // Verify empty cells produce empty targets and oversized recipe returns None in 2x2.
        r.width = 3;
        r.height = 1;
        r.cells = vec![None; 3];
        let br = BookRecipe {
            display_id: 1,
            category: "minecraft:crafting_misc".to_owned(),
            group_id: 0,
            result: &res,
            kind: BookRecipeKind::Shaped {
                width: 3,
                height: 1,
                cells: &r.cells,
            },
        };
        assert!(recipe_targets(&br, 2, 2).is_none());
        assert_eq!(recipe_targets(&br, 3, 3), Some(vec![]));
    }
}
