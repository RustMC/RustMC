//! Crafting recipes loaded from official 26.3 data and pure grid matching.
//!
//! Why: both the player's 2x2 inventory grid and the 3x3 crafting table need a
//! fast, pure, vanilla-accurate matcher that turns a grid of stacks into the
//! output stack and any items left behind (such as empty buckets or the
//! original written book).
//! Done: loading all `crafting_shaped`, `crafting_shapeless`,
//! `crafting_transmute`, `crafting_dye`, `crafting_imbue`, and special recipes
//! (`repair_item`, `firework_rocket`, `firework_star`, `firework_star_fade`,
//! `book_cloning`) with nested item tag resolution; indexed lookup for shaped,
//! shapeless, and transmute recipes; horizontal mirroring and arbitrary
//! positioning for shaped recipes; exact bipartite matching for shapeless
//! recipes; crafting remainders (`milk_bucket` -> `bucket`, `honey_bottle` ->
//! `glass_bottle`, `book_cloning` original book); pure `craft`, `craft_2x2`,
//! and `craft_3x3` entry points.
//! Not done: `crafting_special_bannerduplicate`,
//! `crafting_special_shielddecoration`, `crafting_special_mapextending`,
//! `crafting_decorated_pot` (their item components and map world state are not
//! modeled yet), and non-crafting workstation recipes (smelting, blasting,
//! smoking, campfire, stonecutting, smithing).
//!
//! Sources: Mojang's generated 26.3 `data/minecraft/recipe/*.json` and
//! `data/minecraft/tags/item/*.json`, minecraft.wiki `Crafting`, and live
//! crafting comparisons against the official 26.3 server (`docs/PROVENANCE.md`).

pub mod fuels;
mod load;
mod special;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

pub use load::RecipeError;

use crate::item::{ItemComponents, ItemStack, default_max_stack};
use crate::server::items::ItemTable;

/// Result of matching a crafting grid against [`Recipes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftMatch {
    /// The stack produced in the crafting output slot.
    pub result: ItemStack,
    /// One entry per input grid slot (`width * height`): `Some(stack)` when
    /// consuming one item from that slot leaves a remainder behind (such as an
    /// empty bucket, glass bottle, or original written book), or `None` when
    /// the consumed item leaves nothing behind.
    pub remaining: Vec<Option<ItemStack>>,
}

/// Set of item names accepted by one ingredient slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ingredient {
    items: BTreeSet<String>,
    /// Original tag name (`minecraft:...`, without `#`) when defined as a
    /// single tag in recipe JSON; used for compact recipe-book wire encoding.
    tag: Option<String>,
}

impl Ingredient {
    #[cfg(test)]
    pub(crate) fn from_single(item: &str) -> Self {
        let mut items = BTreeSet::new();
        items.insert(item.to_owned());
        Self { items, tag: None }
    }

    pub(crate) fn matches(&self, item: &str) -> bool {
        self.items.contains(item)
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(String::as_str)
    }

    pub(crate) fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }
}

/// Static recipe result definition (item id, count, and optional components).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultSpec {
    pub id: String,
    pub count: u16,
    pub components: ItemComponents,
}

impl ResultSpec {
    pub(crate) fn build(&self, items: &ItemTable) -> Option<ItemStack> {
        build_stack(&self.id, self.count, self.components.clone(), items)
    }
}

/// Recipe book crafting category protocol id (`minecraft:recipe_book_category`).
pub(crate) const CATEGORY_BUILDING: u32 = 0;
pub(crate) const CATEGORY_REDSTONE: u32 = 1;
pub(crate) const CATEGORY_EQUIPMENT: u32 = 2;
pub(crate) const CATEGORY_MISC: u32 = 3;

#[derive(Debug, Clone)]
pub(crate) struct ShapedRecipe {
    #[cfg(test)]
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub non_empty: usize,
    /// `width * height` row-major pattern cells (trimmed to tight bounding box).
    pub cells: Vec<Option<Ingredient>>,
    pub result: ResultSpec,
    pub category_id: u32,
    pub group: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ShapelessRecipe {
    #[cfg(test)]
    pub name: String,
    pub ingredients: Vec<Ingredient>,
    pub result: ResultSpec,
    pub category_id: u32,
    pub group: Option<String>,
}

/// Entry pointing from a 1-based recipe-book display id to a crafting recipe.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BookEntry {
    pub display_id: u32,
    pub target: BookTarget,
    pub category_id: u32,
    /// `0` when ungrouped, otherwise `1..` unique group id.
    pub group_id: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum BookTarget {
    Shaped(usize),
    Shapeless(usize),
}

/// Borrowed view of one recipe-book entry for wire encoding and `place_recipe`.
pub(crate) struct BookRecipe<'a> {
    pub display_id: u32,
    pub category_id: u32,
    pub group_id: u32,
    pub result: &'a ResultSpec,
    pub kind: BookRecipeKind<'a>,
}

pub(crate) enum BookRecipeKind<'a> {
    Shaped {
        width: usize,
        height: usize,
        cells: &'a [Option<Ingredient>],
    },
    Shapeless {
        ingredients: &'a [Ingredient],
    },
}

#[derive(Debug, Clone)]
pub(crate) struct TransmuteRecipe {
    #[cfg(test)]
    pub name: String,
    pub input: Ingredient,
    pub material: Ingredient,
    pub min_material: usize,
    pub max_material: usize,
    pub add_material_count_to_result: bool,
    /// `None` keeps the input's item id (used by `map_cloning`).
    pub result_id: Option<String>,
    pub result_count: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct DyeRecipe {
    pub target: Ingredient,
    pub dye: Ingredient,
    pub result_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct ImbueRecipe {
    pub source: Ingredient,
    pub material: Ingredient,
    pub result_id: String,
    pub result_count: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct FireworkRocketRecipe {
    pub shell: Ingredient,
    pub fuel: Ingredient,
    pub star: Ingredient,
    pub result_id: String,
    pub result_count: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct FireworkStarRecipe {
    pub fuel: Ingredient,
    pub dye: Ingredient,
    pub shapes: Vec<(crate::item::FireworkShape, Ingredient)>,
    pub trail: Ingredient,
    pub twinkle: Ingredient,
    pub result_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct FireworkStarFadeRecipe {
    pub target: Ingredient,
    pub dye: Ingredient,
}

#[derive(Debug, Clone)]
pub(crate) struct BookCloningRecipe {
    pub source: Ingredient,
    pub material: Ingredient,
}

/// Key into the shaped recipe index: `(width, height, first_non_empty_cell, item_name)`.
type ShapedKey = (usize, usize, usize, String);

/// Which workstation cooks a smelting-family recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FurnaceKind {
    Furnace,
    Blasting,
    Smoking,
}

impl FurnaceKind {
    /// All kinds, in the order tables keep them.
    pub const ALL: [Self; 3] = [Self::Furnace, Self::Blasting, Self::Smoking];

    /// Where the kind is in [`Self::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Furnace => 0,
            Self::Blasting => 1,
            Self::Smoking => 2,
        }
    }

    /// The block, which is also its block entity and menu type.
    #[must_use]
    pub const fn block_id(self) -> &'static str {
        match self {
            Self::Furnace => "minecraft:furnace",
            Self::Blasting => "minecraft:blast_furnace",
            Self::Smoking => "minecraft:smoker",
        }
    }

    /// The kind of a block, if it is one.
    #[must_use]
    pub fn from_block(block: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.block_id() == block)
    }

    /// The window title: `container.` and the block's name.
    #[must_use]
    pub fn title(self) -> String {
        let name = self
            .block_id()
            .strip_prefix("minecraft:")
            .unwrap_or(self.block_id());
        format!("container.{name}")
    }
}

/// One smelting, blasting, or smoking recipe loaded from official 26.3 data.
#[derive(Debug, Clone)]
pub struct SmeltRecipe {
    pub name: String,
    pub(crate) ingredient: Ingredient,
    pub result_id: String,
    /// Base cooking time in ticks from JSON (`cookingtime`, default 200).
    pub base_cooking_time: u16,
    pub experience: f32,
}

impl SmeltRecipe {
    /// Ticks to cook at `speed`, at least one.
    #[must_use]
    pub fn cooking_time(&self, speed: f32) -> u16 {
        ((f32::from(self.base_cooking_time) / speed) as u16).max(1)
    }
}

/// Loaded and indexed crafting and smelting recipes.
#[derive(Debug, Default)]
pub struct Recipes {
    /// What burns, how long and how fast, from the item reports.
    pub fuels: fuels::FuelTable,
    pub(crate) shaped: Vec<ShapedRecipe>,
    pub(crate) shaped_index: HashMap<ShapedKey, Vec<usize>>,
    pub(crate) shapeless: Vec<ShapelessRecipe>,
    /// `shapeless_index[count]` maps an item name from a recipe's rarest
    /// ingredient to candidate recipe indices.
    pub(crate) shapeless_index: [HashMap<String, Vec<usize>>; 10],
    pub(crate) transmute: Vec<TransmuteRecipe>,
    pub(crate) transmute_index: HashMap<String, Vec<usize>>,
    pub(crate) dye: Vec<DyeRecipe>,
    pub(crate) dye_targets: HashMap<String, usize>,
    pub(crate) imbue: Vec<ImbueRecipe>,
    pub(crate) repair_item: bool,
    pub(crate) firework_rocket: Option<FireworkRocketRecipe>,
    pub(crate) firework_star: Option<FireworkStarRecipe>,
    pub(crate) firework_star_fade: Option<FireworkStarFadeRecipe>,
    pub(crate) book_cloning: Option<BookCloningRecipe>,
    pub(crate) smelting: Vec<SmeltRecipe>,
    pub(crate) smelting_index: HashMap<String, usize>,
    pub(crate) blasting: Vec<SmeltRecipe>,
    pub(crate) blasting_index: HashMap<String, usize>,
    pub(crate) smoking: Vec<SmeltRecipe>,
    pub(crate) smoking_index: HashMap<String, usize>,
    pub(crate) curse_enchantments: HashSet<String>,
    pub(crate) book_entries: Vec<BookEntry>,
    pub(crate) loaded_files: usize,
    pub(crate) skipped_special: Vec<PathBuf>,
}

impl Recipes {
    /// Looks up the smelting, blasting, or smoking recipe for `input_item`.
    #[must_use]
    pub fn smelt(&self, kind: FurnaceKind, input_item: &str) -> Option<&SmeltRecipe> {
        let (list, index) = match kind {
            FurnaceKind::Furnace => (&self.smelting, &self.smelting_index),
            FurnaceKind::Blasting => (&self.blasting, &self.blasting_index),
            FurnaceKind::Smoking => (&self.smoking, &self.smoking_index),
        };
        index.get(input_item).and_then(|&idx| list.get(idx))
    }
    /// Iterates every recipe-book entry (shaped and shapeless crafting recipes).
    pub(crate) fn book_recipes(&self) -> impl Iterator<Item = BookRecipe<'_>> {
        self.book_entries
            .iter()
            .filter_map(|entry| self.resolve_book_entry(*entry))
    }

    /// Looks up a recipe-book entry by its 1-based `display_id`.
    pub(crate) fn book_recipe(&self, display_id: u32) -> Option<BookRecipe<'_>> {
        let index = usize::try_from(display_id.checked_sub(1)?).ok()?;
        let entry = *self.book_entries.get(index)?;
        self.resolve_book_entry(entry)
    }

    fn resolve_book_entry(&self, entry: BookEntry) -> Option<BookRecipe<'_>> {
        match entry.target {
            BookTarget::Shaped(idx) => {
                let r = self.shaped.get(idx)?;
                Some(BookRecipe {
                    display_id: entry.display_id,
                    category_id: entry.category_id,
                    group_id: entry.group_id,
                    result: &r.result,
                    kind: BookRecipeKind::Shaped {
                        width: r.width,
                        height: r.height,
                        cells: &r.cells,
                    },
                })
            }
            BookTarget::Shapeless(idx) => {
                let r = self.shapeless.get(idx)?;
                Some(BookRecipe {
                    display_id: entry.display_id,
                    category_id: entry.category_id,
                    group_id: entry.group_id,
                    result: &r.result,
                    kind: BookRecipeKind::Shapeless {
                        ingredients: &r.ingredients,
                    },
                })
            }
        }
    }
    /// Number of crafting recipes active in this matcher.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shaped.len()
            + self.shapeless.len()
            + self.transmute.len()
            + self.dye.len()
            + self.imbue.len()
            + usize::from(self.repair_item)
            + usize::from(self.firework_rocket.is_some())
            + usize::from(self.firework_star.is_some())
            + usize::from(self.firework_star_fade.is_some())
            + usize::from(self.book_cloning.is_some())
    }

    /// Whether no crafting recipes are loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Pure matcher for a 2x2 player inventory crafting grid (row-major).
    #[must_use]
    pub fn craft_2x2(
        &self,
        grid: &[Option<ItemStack>; 4],
        items: &ItemTable,
    ) -> Option<CraftMatch> {
        self.craft(2, 2, grid, items)
    }

    /// Pure matcher for a 3x3 crafting table grid (row-major).
    #[must_use]
    pub fn craft_3x3(
        &self,
        grid: &[Option<ItemStack>; 9],
        items: &ItemTable,
    ) -> Option<CraftMatch> {
        self.craft(3, 3, grid, items)
    }

    /// Pure matcher for any `width x height` crafting grid (`grid.len() == width * height`).
    #[must_use]
    pub fn craft(
        &self,
        width: usize,
        height: usize,
        grid: &[Option<ItemStack>],
        items: &ItemTable,
    ) -> Option<CraftMatch> {
        if width == 0 || height == 0 || grid.len() != width.checked_mul(height)? {
            return None;
        }
        let non_empty: Vec<(usize, &ItemStack)> = grid
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|stack| (idx, stack)))
            .collect();
        if non_empty.is_empty() {
            return None;
        }

        if let Some(result) = self.match_shaped(width, height, grid, non_empty.len(), items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(result) = self.match_shapeless(&non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(result) = self.match_transmute(&non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(matched) = self.match_special(width, height, grid, &non_empty, items) {
            return Some(matched);
        }

        None
    }

    fn match_shaped(
        &self,
        width: usize,
        height: usize,
        grid: &[Option<ItemStack>],
        non_empty_count: usize,
        items: &ItemTable,
    ) -> Option<ItemStack> {
        let mut min_r = height;
        let mut max_r = 0;
        let mut min_c = width;
        let mut max_c = 0;
        for r in 0..height {
            for c in 0..width {
                if grid[r * width + c].is_some() {
                    min_r = min_r.min(r);
                    max_r = max_r.max(r);
                    min_c = min_c.min(c);
                    max_c = max_c.max(c);
                }
            }
        }
        let bw = max_c - min_c + 1;
        let bh = max_r - min_r + 1;

        let mut first_cell = None;
        for br in 0..bh {
            for bc in 0..bw {
                if let Some(stack) = &grid[(min_r + br) * width + (min_c + bc)] {
                    first_cell = Some((br * bw + bc, stack.item()));
                    break;
                }
            }
            if first_cell.is_some() {
                break;
            }
        }
        let (first_idx, first_item) = first_cell?;
        let key = (bw, bh, first_idx, first_item.to_owned());
        let candidates = self.shaped_index.get(&key)?;

        for &recipe_idx in candidates {
            let recipe = &self.shaped[recipe_idx];
            if recipe.non_empty != non_empty_count {
                continue;
            }
            let fits_normal = (0..bh).all(|br| {
                (0..bw).all(|bc| {
                    cell_matches(
                        recipe.cells[br * bw + bc].as_ref(),
                        grid[(min_r + br) * width + (min_c + bc)].as_ref(),
                    )
                })
            });
            let fits_mirrored = !fits_normal
                && (0..bh).all(|br| {
                    (0..bw).all(|bc| {
                        cell_matches(
                            recipe.cells[br * bw + (bw - 1 - bc)].as_ref(),
                            grid[(min_r + br) * width + (min_c + bc)].as_ref(),
                        )
                    })
                });
            if fits_normal || fits_mirrored {
                return recipe.result.build(items);
            }
        }
        None
    }

    fn match_shapeless(
        &self,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        let count = non_empty.len();
        let bucket_map = self.shapeless_index.get(count)?;
        let mut seen_items: Vec<&str> = Vec::with_capacity(count);
        let mut candidates: Vec<usize> = Vec::new();
        for (_, stack) in non_empty {
            let name = stack.item();
            if seen_items.contains(&name) {
                continue;
            }
            seen_items.push(name);
            if let Some(list) = bucket_map.get(name) {
                for &idx in list {
                    if !candidates.contains(&idx) {
                        candidates.push(idx);
                    }
                }
            }
        }
        candidates.sort_unstable();
        for idx in candidates {
            let recipe = &self.shapeless[idx];
            if shapeless_bipartite_match(&recipe.ingredients, non_empty) {
                return recipe.result.build(items);
            }
        }
        None
    }

    fn match_transmute(
        &self,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        if non_empty.len() < 2 {
            return None;
        }
        let mut candidates: Vec<usize> = Vec::new();
        for (_, stack) in non_empty {
            if let Some(list) = self.transmute_index.get(stack.item()) {
                for &idx in list {
                    if !candidates.contains(&idx) {
                        candidates.push(idx);
                    }
                }
            }
        }
        candidates.sort_unstable();
        for idx in candidates {
            let recipe = &self.transmute[idx];
            let material_count = non_empty.len() - 1;
            if !(recipe.min_material..=recipe.max_material).contains(&material_count) {
                continue;
            }
            // Find the single input slot such that every other slot matches `material`.
            let input_stack = non_empty.iter().enumerate().find_map(|(pos, (_, stack))| {
                if !recipe.input.matches(stack.item()) {
                    return None;
                }
                let rest_ok = non_empty
                    .iter()
                    .enumerate()
                    .all(|(other, (_, s))| other == pos || recipe.material.matches(s.item()));
                rest_ok.then_some(*stack)
            });
            let Some(input_stack) = input_stack else {
                continue;
            };
            let result_id = match &recipe.result_id {
                Some(id) => {
                    // Measured on official 26.3: dyeing a bundle/shulker to its
                    // own color produces no result.
                    if id == input_stack.item() {
                        continue;
                    }
                    id.as_str()
                }
                None => input_stack.item(),
            };
            let count = if recipe.add_material_count_to_result {
                recipe.result_count.saturating_add(material_count as u16)
            } else {
                recipe.result_count
            };
            return build_stack(result_id, count, input_stack.components().clone(), items);
        }
        None
    }
}

fn cell_matches(ingredient: Option<&Ingredient>, stack: Option<&ItemStack>) -> bool {
    match (ingredient, stack) {
        (None, None) => true,
        (Some(ing), Some(stack)) => ing.matches(stack.item()),
        _ => false,
    }
}

/// Exact bipartite matching (augmenting-path DFS) between `ingredients` and
/// `non_empty` grid items (same length, at most 9).
fn shapeless_bipartite_match(
    ingredients: &[Ingredient],
    non_empty: &[(usize, &ItemStack)],
) -> bool {
    let n = ingredients.len();
    if n != non_empty.len() {
        return false;
    }
    let mut matched_slot: Vec<Option<usize>> = vec![None; n];
    for ing_idx in 0..n {
        let mut visited = vec![false; n];
        if !augment(
            ing_idx,
            ingredients,
            non_empty,
            &mut matched_slot,
            &mut visited,
        ) {
            return false;
        }
    }
    true
}

fn augment(
    ing_idx: usize,
    ingredients: &[Ingredient],
    non_empty: &[(usize, &ItemStack)],
    matched_slot: &mut [Option<usize>],
    visited: &mut [bool],
) -> bool {
    for (slot_pos, (_, stack)) in non_empty.iter().enumerate() {
        if visited[slot_pos] || !ingredients[ing_idx].matches(stack.item()) {
            continue;
        }
        visited[slot_pos] = true;
        let can_use = match matched_slot[slot_pos] {
            None => true,
            Some(prev_ing) => augment(prev_ing, ingredients, non_empty, matched_slot, visited),
        };
        if can_use {
            matched_slot[slot_pos] = Some(ing_idx);
            return true;
        }
    }
    false
}

/// Builds a validated [`ItemStack`] using `items.max_stack(id)` when known.
pub(crate) fn build_stack(
    id: &str,
    count: u16,
    components: ItemComponents,
    items: &ItemTable,
) -> Option<ItemStack> {
    let max_stack = items.max_stack(id).unwrap_or_else(|| default_max_stack(id));
    ItemStack::try_new(id, count, max_stack)
        .ok()?
        .with_components(components)
        .ok()
}

/// Item left behind in the crafting grid when consuming one `item`, matching
/// official 26.3 (`milk_bucket` -> `bucket`, `honey_bottle` -> `glass_bottle`,
/// etc.; `lingering_potion` leaves nothing behind).
#[must_use]
pub fn crafting_remainder(item: &str, items: &ItemTable) -> Option<ItemStack> {
    let remainder = match item {
        "minecraft:milk_bucket"
        | "minecraft:water_bucket"
        | "minecraft:lava_bucket"
        | "minecraft:powder_snow_bucket" => "minecraft:bucket",
        "minecraft:honey_bottle" | "minecraft:dragon_breath" => "minecraft:glass_bottle",
        _ => return None,
    };
    build_stack(remainder, 1, ItemComponents::new(), items)
}

pub(crate) fn default_remainders(
    grid: &[Option<ItemStack>],
    items: &ItemTable,
) -> Vec<Option<ItemStack>> {
    grid.iter()
        .map(|slot| {
            slot.as_ref()
                .and_then(|s| crafting_remainder(s.item(), items))
        })
        .collect()
}
