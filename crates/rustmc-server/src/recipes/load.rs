//! Loading crafting recipes, item tags, and curse enchantment tags from the
//! official 26.3 data directory and building the fast lookup indices.
//!
//! Why: keeping JSON parsing and tag resolution separate from runtime matching
//! keeps both files small and makes every error name the exact file that failed.
//! Done: `crafting_shaped`, `crafting_shapeless`, `crafting_transmute`,
//! `crafting_dye`, `crafting_imbue`, `crafting_special_repairitem`,
//! `crafting_special_firework_rocket`, `crafting_special_firework_star`,
//! `crafting_special_firework_star_fade`, and `crafting_special_bookcloning`,
//! plus nested `#tag` resolution with cycle depth bounds and shaped/shapeless/
//! transmute index construction.
//! Not done: banner duplicate, shield decoration, map extending, decorated pot,
//! and non-crafting workstation recipes (smelting, stonecutting, smithing).
//!
//! Sources: Mojang's generated 26.3 `data/minecraft/recipe/*.json`,
//! `data/minecraft/tags/item/*.json`, and
//! `data/minecraft/tags/enchantment/curse.json`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::fuels::FuelTable;
use super::{
    BookCloningRecipe, BookEntry, BookTarget, CATEGORY_BUILDING, CATEGORY_EQUIPMENT, CATEGORY_MISC,
    CATEGORY_REDSTONE, DyeRecipe, FireworkRocketRecipe, FireworkStarFadeRecipe, FireworkStarRecipe,
    ImbueRecipe, Ingredient, Recipes, ResultSpec, ShapedRecipe, ShapelessRecipe, SmeltRecipe,
    TransmuteRecipe,
};
use crate::item::{
    DEFAULT_STEW_EFFECT_DURATION_TICKS, FireworkShape, ItemComponents, SuspiciousStewEffect,
};

/// Nesting allowed for tags that include other tags, against cycles.
const MAX_TAG_DEPTH: usize = 16;

/// Why the recipe data could not be loaded.
#[derive(Debug)]
pub enum RecipeError {
    Io(PathBuf, std::io::Error),
    Invalid(PathBuf, String),
}

impl fmt::Display for RecipeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Invalid(path, what) => write!(f, "{}: {what}", path.display()),
        }
    }
}

impl std::error::Error for RecipeError {}

impl Recipes {
    /// Loads `<data>/minecraft/recipe/*.json`, resolving item tags from
    /// `<data>/minecraft/tags/item/*.json` and curse enchantments from
    /// `<data>/minecraft/tags/enchantment/curse.json`.
    pub fn load(data: &Path) -> Result<Self, RecipeError> {
        let root = data.join("minecraft");
        let recipe_dir = root.join("recipe");
        let mut paths = Vec::new();
        let entries = std::fs::read_dir(&recipe_dir)
            .map_err(|error| RecipeError::Io(recipe_dir.clone(), error))?;
        for entry in entries {
            let path = entry
                .map_err(|error| RecipeError::Io(recipe_dir.clone(), error))?
                .path();
            if path.extension().is_some_and(|ext| ext == "json") {
                paths.push(path);
            }
        }
        paths.sort();

        let mut loader = Loader {
            root,
            file: PathBuf::new(),
            tag_cache: HashMap::new(),
        };
        let mut recipes = Self {
            curse_enchantments: loader.load_curses(),
            ..Self::default()
        };

        for path in paths {
            loader.file = path.clone();
            let value = loader.read(&path)?;
            let _name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|stem| format!("minecraft:{stem}"))
                .ok_or_else(|| loader.invalid("non-utf8 recipe filename"))?;
            recipes.loaded_files += 1;
            loader.load_recipe(&_name, &value, &mut recipes)?;
        }

        if recipes.is_empty() {
            return Err(RecipeError::Invalid(
                recipe_dir,
                "no crafting recipes loaded".to_owned(),
            ));
        }

        recipes.fuels = FuelTable::from_tags(|tag| {
            let mut items = BTreeSet::new();
            // A tag the data does not have holds no fuel.
            let _ = loader.add_item(&format!("#minecraft:{tag}"), &mut items, 0);
            items.into_iter().collect()
        });
        recipes.build_indices();
        Ok(recipes)
    }

    /// Builds lookup indices for shaped, shapeless, transmute, and dye recipes.
    pub(crate) fn build_indices(&mut self) {
        self.shaped_index.clear();
        for (idx, recipe) in self.shaped.iter().enumerate() {
            // Normal orientation first non-empty cell.
            if let Some((first_idx, ing)) = recipe
                .cells
                .iter()
                .enumerate()
                .find_map(|(i, c)| c.as_ref().map(|ing| (i, ing)))
            {
                for item in ing.iter() {
                    let entry = self
                        .shaped_index
                        .entry((recipe.width, recipe.height, first_idx, item.to_owned()))
                        .or_default();
                    if !entry.contains(&idx) {
                        entry.push(idx);
                    }
                }
            }
            // Horizontally mirrored orientation first non-empty cell.
            let mut mirrored_first = None;
            for r in 0..recipe.height {
                for c in 0..recipe.width {
                    let src_c = recipe.width - 1 - c;
                    if let Some(ing) = &recipe.cells[r * recipe.width + src_c] {
                        mirrored_first = Some((r * recipe.width + c, ing));
                        break;
                    }
                }
                if mirrored_first.is_some() {
                    break;
                }
            }
            if let Some((first_idx, ing)) = mirrored_first {
                for item in ing.iter() {
                    let entry = self
                        .shaped_index
                        .entry((recipe.width, recipe.height, first_idx, item.to_owned()))
                        .or_default();
                    if !entry.contains(&idx) {
                        entry.push(idx);
                    }
                }
            }
        }

        for map in &mut self.shapeless_index {
            map.clear();
        }
        for (idx, recipe) in self.shapeless.iter().enumerate() {
            let count = recipe.ingredients.len();
            if let Some(map) = self.shapeless_index.get_mut(count)
                && let Some(rarest) = recipe.ingredients.iter().min_by_key(|ing| ing.len())
            {
                for item in rarest.iter() {
                    let entry = map.entry(item.to_owned()).or_default();
                    if !entry.contains(&idx) {
                        entry.push(idx);
                    }
                }
            }
        }

        self.transmute_index.clear();
        for (idx, recipe) in self.transmute.iter().enumerate() {
            for item in recipe.material.iter() {
                let entry = self.transmute_index.entry(item.to_owned()).or_default();
                if !entry.contains(&idx) {
                    entry.push(idx);
                }
            }
        }

        self.dye_targets.clear();
        for (idx, recipe) in self.dye.iter().enumerate() {
            for item in recipe.target.iter() {
                self.dye_targets.insert(item.to_owned(), idx);
            }
        }

        self.smelting_index.clear();
        for (idx, recipe) in self.smelting.iter().enumerate() {
            for item in recipe.ingredient.iter() {
                self.smelting_index.entry(item.to_owned()).or_insert(idx);
            }
        }
        self.blasting_index.clear();
        for (idx, recipe) in self.blasting.iter().enumerate() {
            for item in recipe.ingredient.iter() {
                self.blasting_index.entry(item.to_owned()).or_insert(idx);
            }
        }
        self.smoking_index.clear();
        for (idx, recipe) in self.smoking.iter().enumerate() {
            for item in recipe.ingredient.iter() {
                self.smoking_index.entry(item.to_owned()).or_insert(idx);
            }
        }

        // Build deterministic 1-based recipe book entries for shaped and shapeless
        // crafting recipes, assigning compact 1-based group ids for shared groups.
        self.book_entries.clear();
        let mut group_ids: HashMap<&str, u32> = HashMap::new();
        let mut next_group: u32 = 1;
        let mut next_display: u32 = 1;
        for (idx, recipe) in self.shaped.iter().enumerate() {
            let group_id = match recipe.group.as_deref() {
                Some(g) if !g.is_empty() => *group_ids.entry(g).or_insert_with(|| {
                    let id = next_group;
                    next_group += 1;
                    id
                }),
                _ => 0,
            };
            self.book_entries.push(BookEntry {
                display_id: next_display,
                target: BookTarget::Shaped(idx),
                category_id: recipe.category_id,
                group_id,
            });
            next_display += 1;
        }
        for (idx, recipe) in self.shapeless.iter().enumerate() {
            let group_id = match recipe.group.as_deref() {
                Some(g) if !g.is_empty() => *group_ids.entry(g).or_insert_with(|| {
                    let id = next_group;
                    next_group += 1;
                    id
                }),
                _ => 0,
            };
            self.book_entries.push(BookEntry {
                display_id: next_display,
                target: BookTarget::Shapeless(idx),
                category_id: recipe.category_id,
                group_id,
            });
            next_display += 1;
        }
    }
}

fn parse_crafting_category(value: &Value) -> u32 {
    match value.get("category").and_then(Value::as_str) {
        Some("building") => CATEGORY_BUILDING,
        Some("redstone") => CATEGORY_REDSTONE,
        Some("equipment") => CATEGORY_EQUIPMENT,
        _ => CATEGORY_MISC,
    }
}

fn parse_group(value: &Value) -> Option<String> {
    value
        .get("group")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

struct Loader {
    root: PathBuf,
    file: PathBuf,
    tag_cache: HashMap<String, BTreeSet<String>>,
}

impl Loader {
    fn invalid(&self, what: impl Into<String>) -> RecipeError {
        RecipeError::Invalid(self.file.clone(), what.into())
    }

    fn read(&self, path: &Path) -> Result<Value, RecipeError> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| RecipeError::Io(path.to_path_buf(), error))?;
        serde_json::from_str(&text)
            .map_err(|error| RecipeError::Invalid(path.to_path_buf(), error.to_string()))
    }

    fn load_curses(&self) -> HashSet<String> {
        let mut curses = HashSet::new();
        let path = self
            .root
            .join("tags")
            .join("enchantment")
            .join("curse.json");
        if let Ok(value) = self.read(&path)
            && let Some(values) = value.get("values").and_then(Value::as_array)
        {
            for entry in values {
                if let Some(id) = entry
                    .as_str()
                    .or_else(|| entry.get("id").and_then(Value::as_str))
                    && !id.starts_with('#')
                {
                    curses.insert(id.to_owned());
                }
            }
        }
        if curses.is_empty() {
            curses.insert("minecraft:binding_curse".to_owned());
            curses.insert("minecraft:vanishing_curse".to_owned());
        }
        curses
    }

    fn load_recipe(
        &mut self,
        name: &str,
        value: &Value,
        out: &mut Recipes,
    ) -> Result<(), RecipeError> {
        let recipe_type = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| self.invalid("recipe without type"))?;
        match recipe_type {
            "minecraft:crafting_shaped" => {
                out.shaped.push(self.parse_shaped(name, value)?);
            }
            "minecraft:crafting_shapeless" => {
                out.shapeless.push(self.parse_shapeless(name, value)?);
            }
            "minecraft:crafting_transmute" => {
                out.transmute.push(self.parse_transmute(name, value)?);
            }
            "minecraft:crafting_dye" => {
                out.dye.push(self.parse_dye(value)?);
            }
            "minecraft:crafting_imbue" => {
                out.imbue.push(self.parse_imbue(value)?);
            }
            "minecraft:crafting_special_repairitem" => {
                out.repair_item = true;
            }
            "minecraft:crafting_special_firework_rocket" => {
                out.firework_rocket = Some(self.parse_firework_rocket(value)?);
            }
            "minecraft:crafting_special_firework_star" => {
                out.firework_star = Some(self.parse_firework_star(value)?);
            }
            "minecraft:crafting_special_firework_star_fade" => {
                out.firework_star_fade = Some(self.parse_firework_star_fade(value)?);
            }
            "minecraft:crafting_special_bookcloning" => {
                out.book_cloning = Some(self.parse_book_cloning(value)?);
            }
            // Special crafting recipes whose item components or world state are
            // not yet modeled; recorded explicitly.
            "minecraft:crafting_special_bannerduplicate"
            | "minecraft:crafting_special_shielddecoration"
            | "minecraft:crafting_special_mapextending"
            | "minecraft:crafting_decorated_pot" => {
                out.skipped_special.push(self.file.clone());
            }
            "minecraft:smelting" => {
                out.smelting.push(self.parse_smelt(name, value)?);
            }
            "minecraft:blasting" => {
                out.blasting.push(self.parse_smelt(name, value)?);
            }
            "minecraft:smoking" => {
                out.smoking.push(self.parse_smelt(name, value)?);
            }
            // Other workstation recipes are outside crafting/furnace matching.
            "minecraft:campfire_cooking"
            | "minecraft:stonecutting"
            | "minecraft:smithing_transform"
            | "minecraft:smithing_trim" => {}
            other => {
                return Err(self.invalid(format!("unsupported recipe type {other}")));
            }
        }
        Ok(())
    }

    fn parse_shaped(&mut self, _name: &str, value: &Value) -> Result<ShapedRecipe, RecipeError> {
        let pattern_arr = value
            .get("pattern")
            .and_then(Value::as_array)
            .ok_or_else(|| self.invalid("shaped recipe without pattern"))?;
        if pattern_arr.is_empty() || pattern_arr.len() > 3 {
            return Err(self.invalid("shaped pattern must have 1..=3 rows"));
        }
        let mut rows: Vec<Vec<char>> = Vec::with_capacity(pattern_arr.len());
        let mut raw_width = 0usize;
        for row_val in pattern_arr {
            let row_str = row_val
                .as_str()
                .ok_or_else(|| self.invalid("shaped pattern row is not a string"))?;
            let chars: Vec<char> = row_str.chars().collect();
            if chars.is_empty() || chars.len() > 3 {
                return Err(self.invalid("shaped pattern row must have 1..=3 columns"));
            }
            raw_width = raw_width.max(chars.len());
            rows.push(chars);
        }
        for row in &mut rows {
            row.resize(raw_width, ' ');
        }

        let key_obj = value
            .get("key")
            .and_then(Value::as_object)
            .ok_or_else(|| self.invalid("shaped recipe without key"))?;
        let mut key_map: HashMap<char, Ingredient> = HashMap::new();
        for (k, v) in key_obj {
            let mut chars = k.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                return Err(self.invalid(format!("shaped key `{k}` is not a single character")));
            };
            key_map.insert(ch, self.parse_ingredient(v)?);
        }

        // Trim empty outer rows and columns to tight bounding box.
        let raw_height = rows.len();
        let mut min_r = raw_height;
        let mut max_r = 0;
        let mut min_c = raw_width;
        let mut max_c = 0;
        let mut non_empty = 0usize;
        for (r, row) in rows.iter().enumerate() {
            for (c, &ch) in row.iter().enumerate() {
                if ch != ' ' {
                    min_r = min_r.min(r);
                    max_r = max_r.max(r);
                    min_c = min_c.min(c);
                    max_c = max_c.max(c);
                    non_empty += 1;
                }
            }
        }
        if non_empty == 0 {
            return Err(self.invalid("shaped pattern has no ingredients"));
        }
        let width = max_c - min_c + 1;
        let height = max_r - min_r + 1;
        let mut cells = Vec::with_capacity(width * height);
        for row in &rows[min_r..=max_r] {
            for &ch in &row[min_c..=max_c] {
                if ch == ' ' {
                    cells.push(None);
                } else {
                    let ing = key_map
                        .get(&ch)
                        .cloned()
                        .ok_or_else(|| self.invalid(format!("pattern key `{ch}` missing")))?;
                    cells.push(Some(ing));
                }
            }
        }
        let result = self.parse_result(
            value
                .get("result")
                .ok_or_else(|| self.invalid("shaped recipe without result"))?,
        )?;
        Ok(ShapedRecipe {
            #[cfg(test)]
            name: _name.to_owned(),
            width,
            height,
            non_empty,
            cells,
            result,
            category_id: parse_crafting_category(value),
            group: parse_group(value),
        })
    }

    fn parse_shapeless(
        &mut self,
        _name: &str,
        value: &Value,
    ) -> Result<ShapelessRecipe, RecipeError> {
        let list = value
            .get("ingredients")
            .and_then(Value::as_array)
            .ok_or_else(|| self.invalid("shapeless recipe without ingredients"))?;
        if list.is_empty() || list.len() > 9 {
            return Err(self.invalid("shapeless recipe must have 1..=9 ingredients"));
        }
        let mut ingredients = Vec::with_capacity(list.len());
        for entry in list {
            ingredients.push(self.parse_ingredient(entry)?);
        }
        let result = self.parse_result(
            value
                .get("result")
                .ok_or_else(|| self.invalid("shapeless recipe without result"))?,
        )?;
        Ok(ShapelessRecipe {
            #[cfg(test)]
            name: _name.to_owned(),
            ingredients,
            result,
            category_id: parse_crafting_category(value),
            group: parse_group(value),
        })
    }

    fn parse_transmute(
        &mut self,
        _name: &str,
        value: &Value,
    ) -> Result<TransmuteRecipe, RecipeError> {
        let input = self.parse_ingredient(
            value
                .get("input")
                .ok_or_else(|| self.invalid("transmute recipe without input"))?,
        )?;
        let material = self.parse_ingredient(
            value
                .get("material")
                .ok_or_else(|| self.invalid("transmute recipe without material"))?,
        )?;
        let (min_material, max_material) = match value.get("material_count") {
            None => (1, 1),
            Some(mc) => {
                let min = mc.get("min").and_then(Value::as_u64).unwrap_or(1) as usize;
                let max = mc.get("max").and_then(Value::as_u64).unwrap_or(1) as usize;
                (min, max)
            }
        };
        let add_material_count_to_result = value
            .get("add_material_count_to_result")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let result_obj = value
            .get("result")
            .and_then(Value::as_object)
            .ok_or_else(|| self.invalid("transmute recipe without result object"))?;
        let result_id = result_obj
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let result_count = result_obj
            .get("count")
            .and_then(Value::as_u64)
            .and_then(|c| u16::try_from(c).ok())
            .unwrap_or(1);
        Ok(TransmuteRecipe {
            #[cfg(test)]
            name: _name.to_owned(),
            input,
            material,
            min_material,
            max_material,
            add_material_count_to_result,
            result_id,
            result_count,
        })
    }

    fn parse_dye(&mut self, value: &Value) -> Result<DyeRecipe, RecipeError> {
        let target = self.parse_ingredient(
            value
                .get("target")
                .ok_or_else(|| self.invalid("dye recipe without target"))?,
        )?;
        let dye = self.parse_ingredient(
            value
                .get("dye")
                .ok_or_else(|| self.invalid("dye recipe without dye"))?,
        )?;
        let result_id = value
            .get("result")
            .and_then(|r| r.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| self.invalid("dye recipe without result.id"))?
            .to_owned();
        Ok(DyeRecipe {
            target,
            dye,
            result_id,
        })
    }

    fn parse_imbue(&mut self, value: &Value) -> Result<ImbueRecipe, RecipeError> {
        let source = self.parse_ingredient(
            value
                .get("source")
                .ok_or_else(|| self.invalid("imbue recipe without source"))?,
        )?;
        let material = self.parse_ingredient(
            value
                .get("material")
                .ok_or_else(|| self.invalid("imbue recipe without material"))?,
        )?;
        let result = self.parse_result(
            value
                .get("result")
                .ok_or_else(|| self.invalid("imbue recipe without result"))?,
        )?;
        Ok(ImbueRecipe {
            source,
            material,
            result_id: result.id,
            result_count: result.count,
        })
    }

    fn parse_firework_rocket(
        &mut self,
        value: &Value,
    ) -> Result<FireworkRocketRecipe, RecipeError> {
        let shell = self.parse_ingredient(
            value
                .get("shell")
                .ok_or_else(|| self.invalid("firework_rocket without shell"))?,
        )?;
        let fuel = self.parse_ingredient(
            value
                .get("fuel")
                .ok_or_else(|| self.invalid("firework_rocket without fuel"))?,
        )?;
        let star = self.parse_ingredient(
            value
                .get("star")
                .ok_or_else(|| self.invalid("firework_rocket without star"))?,
        )?;
        let result = self.parse_result(
            value
                .get("result")
                .ok_or_else(|| self.invalid("firework_rocket without result"))?,
        )?;
        Ok(FireworkRocketRecipe {
            shell,
            fuel,
            star,
            result_id: result.id,
            result_count: result.count,
        })
    }

    fn parse_firework_star(&mut self, value: &Value) -> Result<FireworkStarRecipe, RecipeError> {
        let fuel = self.parse_ingredient(
            value
                .get("fuel")
                .ok_or_else(|| self.invalid("firework_star without fuel"))?,
        )?;
        let dye = self.parse_ingredient(
            value
                .get("dye")
                .ok_or_else(|| self.invalid("firework_star without dye"))?,
        )?;
        let shapes_obj = value
            .get("shapes")
            .and_then(Value::as_object)
            .ok_or_else(|| self.invalid("firework_star without shapes"))?;
        let mut shapes = Vec::with_capacity(shapes_obj.len());
        for (shape_name, ing_val) in shapes_obj {
            let shape = FireworkShape::from_name(shape_name)
                .ok_or_else(|| self.invalid(format!("unknown firework shape `{shape_name}`")))?;
            shapes.push((shape, self.parse_ingredient(ing_val)?));
        }
        let trail = self.parse_ingredient(
            value
                .get("trail")
                .ok_or_else(|| self.invalid("firework_star without trail"))?,
        )?;
        let twinkle = self.parse_ingredient(
            value
                .get("twinkle")
                .ok_or_else(|| self.invalid("firework_star without twinkle"))?,
        )?;
        let result = self.parse_result(
            value
                .get("result")
                .ok_or_else(|| self.invalid("firework_star without result"))?,
        )?;
        Ok(FireworkStarRecipe {
            fuel,
            dye,
            shapes,
            trail,
            twinkle,
            result_id: result.id,
        })
    }

    fn parse_firework_star_fade(
        &mut self,
        value: &Value,
    ) -> Result<FireworkStarFadeRecipe, RecipeError> {
        let target = self.parse_ingredient(
            value
                .get("target")
                .ok_or_else(|| self.invalid("firework_star_fade without target"))?,
        )?;
        let dye = self.parse_ingredient(
            value
                .get("dye")
                .ok_or_else(|| self.invalid("firework_star_fade without dye"))?,
        )?;
        Ok(FireworkStarFadeRecipe { target, dye })
    }

    fn parse_smelt(&mut self, name: &str, value: &Value) -> Result<SmeltRecipe, RecipeError> {
        const DEFAULT_COOKING_TIME: u16 = 200;
        let ingredient = self.parse_ingredient(
            value
                .get("ingredient")
                .ok_or_else(|| self.invalid("smelting recipe without ingredient"))?,
        )?;
        let result = self.parse_result(
            value
                .get("result")
                .ok_or_else(|| self.invalid("smelting recipe without result"))?,
        )?;
        let base_cooking_time = match value.get("cookingtime") {
            None => DEFAULT_COOKING_TIME,
            Some(v) => v
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| self.invalid("invalid smelting cookingtime"))?,
        };
        let experience = value
            .get("experience")
            .and_then(Value::as_f64)
            .map_or(0.0, |v| v as f32);
        Ok(SmeltRecipe {
            name: name.to_owned(),
            ingredient,
            result_id: result.id,
            base_cooking_time,
            experience,
        })
    }

    fn parse_book_cloning(&mut self, value: &Value) -> Result<BookCloningRecipe, RecipeError> {
        let source = self.parse_ingredient(
            value
                .get("source")
                .ok_or_else(|| self.invalid("book_cloning without source"))?,
        )?;
        let material = self.parse_ingredient(
            value
                .get("material")
                .ok_or_else(|| self.invalid("book_cloning without material"))?,
        )?;
        Ok(BookCloningRecipe { source, material })
    }

    fn parse_result(&self, value: &Value) -> Result<ResultSpec, RecipeError> {
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| self.invalid("result without id"))?
            .to_owned();
        let count = match value.get("count") {
            None => 1,
            Some(c) => c
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| self.invalid("invalid result count"))?,
        };
        let mut components = ItemComponents::new();
        if let Some(comp_val) = value.get("components") {
            let comp_obj = comp_val
                .as_object()
                .ok_or_else(|| self.invalid("result components is not an object"))?;
            for (comp_name, comp_body) in comp_obj {
                match comp_name.as_str() {
                    "minecraft:suspicious_stew_effects" => {
                        let list = comp_body
                            .as_array()
                            .ok_or_else(|| self.invalid("suspicious_stew_effects not a list"))?;
                        let mut effects = Vec::with_capacity(list.len());
                        for entry in list {
                            let eff_id = entry
                                .get("id")
                                .and_then(Value::as_str)
                                .ok_or_else(|| self.invalid("stew effect without id"))?;
                            let duration = entry
                                .get("duration")
                                .and_then(Value::as_u64)
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(DEFAULT_STEW_EFFECT_DURATION_TICKS);
                            let effect = SuspiciousStewEffect::try_new(eff_id, duration)
                                .map_err(|e| self.invalid(e.to_string()))?;
                            effects.push(effect);
                        }
                        components
                            .set_suspicious_stew_effects(effects)
                            .map_err(|e| self.invalid(e.to_string()))?;
                    }
                    other => {
                        return Err(
                            self.invalid(format!("unsupported recipe result component `{other}`"))
                        );
                    }
                }
            }
        }
        Ok(ResultSpec {
            id,
            count,
            components,
        })
    }

    fn parse_ingredient(&mut self, value: &Value) -> Result<Ingredient, RecipeError> {
        let mut items = BTreeSet::new();
        let mut tag = None;
        match value {
            Value::String(name) => {
                if let Some(stripped) = name.strip_prefix('#') {
                    tag = Some(stripped.to_owned());
                }
                self.add_item(name, &mut items, 0)?;
            }
            Value::Array(list) => {
                for entry in list {
                    let name = entry
                        .as_str()
                        .ok_or_else(|| self.invalid("ingredient list entry is not a string"))?;
                    self.add_item(name, &mut items, 0)?;
                }
            }
            _ => return Err(self.invalid("malformed ingredient")),
        }
        if items.is_empty() {
            return Err(self.invalid("ingredient resolves to no items"));
        }
        Ok(Ingredient { items, tag })
    }

    fn add_item(
        &mut self,
        name: &str,
        out: &mut BTreeSet<String>,
        depth: usize,
    ) -> Result<(), RecipeError> {
        let Some(tag) = name.strip_prefix('#') else {
            out.insert(name.to_owned());
            return Ok(());
        };
        if let Some(cached) = self.tag_cache.get(tag) {
            out.extend(cached.iter().cloned());
            return Ok(());
        }
        if depth > MAX_TAG_DEPTH {
            return Err(self.invalid(format!("item tag {tag} nests too deeply")));
        }
        let path = tag.strip_prefix("minecraft:").unwrap_or(tag);
        let file = self
            .root
            .join("tags")
            .join("item")
            .join(format!("{path}.json"));
        let value = self.read(&file)?;
        let mut resolved = BTreeSet::new();
        for entry in value
            .get("values")
            .and_then(Value::as_array)
            .ok_or_else(|| self.invalid(format!("tag {tag} without values")))?
        {
            let id = entry
                .as_str()
                .or_else(|| entry.get("id").and_then(Value::as_str))
                .ok_or_else(|| self.invalid(format!("malformed tag entry in {tag}")))?;
            self.add_item(id, &mut resolved, depth + 1)?;
        }
        out.extend(resolved.iter().cloned());
        self.tag_cache.insert(tag.to_owned(), resolved);
        Ok(())
    }
}
