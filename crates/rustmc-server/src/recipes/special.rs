//! Special crafting recipes whose outputs depend on item components rather
//! than static JSON fields.
//!
//! Why: tool repair, leather armor dyeing, tipped arrows, firework stars and
//! rockets, and written book cloning are code-driven in the official server
//! rather than fixed input-to-output tables.
//! Done: `crafting_dye`, `crafting_imbue` (`tipped_arrow`), `repair_item`,
//! `firework_star`, `firework_star_fade`, `firework_rocket`, and `book_cloning`.
//! Not done: `banner_duplicate`, `shield_decoration`, `map_extending`, and
//! `decorated_pot`.
//!
//! Sources: Mojang's generated 26.3 recipe descriptors (`data/minecraft/recipe/`)
//! and direct black-box measurements of every recipe and all 16 dye colors on
//! the official 26.3 server (`docs/PROVENANCE.md`).

use std::collections::BTreeMap;

use super::{CraftMatch, Recipes, build_stack, default_remainders};
use crate::item::{FireworkExplosion, FireworkShape, Fireworks, ItemComponents, ItemStack};
use crate::server::items::ItemTable;

/// Repair bonus durability as a percentage of `max_damage` (5%, rounded down;
/// verified on official 26.3: iron pickaxe 200+200 -> 138, diamond sword
/// 1000+1000 -> 361).
const REPAIR_BONUS_PERCENT: u32 = 5;
/// Maximum gunpowder count accepted by `firework_rocket` (flight duration 1..=3).
const MAX_ROCKET_FUEL: usize = 3;
/// Highest written-book generation that may still be cloned (`0 -> 1`, `1 -> 2`;
/// generation 2 produces no result, verified on official 26.3).
const MAX_CLONEABLE_BOOK_GENERATION: u32 = 1;

/// Leather armor dye RGB values (`minecraft:dyed_color`), measured on official
/// 26.3 across all 16 dyes.
#[must_use]
pub(crate) fn leather_dye_rgb(item: &str) -> Option<i32> {
    Some(match item {
        "minecraft:white_dye" => 0x00F9_FFFE,
        "minecraft:orange_dye" => 0x00F9_801D,
        "minecraft:magenta_dye" => 0x00C7_4EBD,
        "minecraft:light_blue_dye" => 0x003A_B3DA,
        "minecraft:yellow_dye" => 0x00FE_D83D,
        "minecraft:lime_dye" => 0x0080_C71F,
        "minecraft:pink_dye" => 0x00F3_8BAA,
        "minecraft:gray_dye" => 0x0047_4F52,
        "minecraft:light_gray_dye" => 0x009D_9D97,
        "minecraft:cyan_dye" => 0x0016_9C9C,
        "minecraft:purple_dye" => 0x0089_32B8,
        "minecraft:blue_dye" => 0x003C_44AA,
        "minecraft:brown_dye" => 0x0083_5432,
        "minecraft:green_dye" => 0x005E_7C16,
        "minecraft:red_dye" => 0x00B0_2E26,
        "minecraft:black_dye" => 0x001D_1D21,
        _ => return None,
    })
}

/// Firework star dye RGB values (`minecraft:firework_explosion`), measured on
/// official 26.3 across all 16 dyes.
#[must_use]
pub(crate) fn firework_dye_rgb(item: &str) -> Option<i32> {
    Some(match item {
        "minecraft:white_dye" => 0x00F0_F0F0,
        "minecraft:orange_dye" => 0x00EB_8844,
        "minecraft:magenta_dye" => 0x00C3_54CD,
        "minecraft:light_blue_dye" => 0x0066_89D3,
        "minecraft:yellow_dye" => 0x00DE_CF2A,
        "minecraft:lime_dye" => 0x0041_CD34,
        "minecraft:pink_dye" => 0x00D8_8198,
        "minecraft:gray_dye" => 0x0043_4343,
        "minecraft:light_gray_dye" => 0x00AB_ABAB,
        "minecraft:cyan_dye" => 0x0028_7697,
        "minecraft:purple_dye" => 0x007B_2FBE,
        "minecraft:blue_dye" => 0x0025_3192,
        "minecraft:brown_dye" => 0x0051_301A,
        "minecraft:green_dye" => 0x003B_511A,
        "minecraft:red_dye" => 0x00B3_312C,
        "minecraft:black_dye" => 0x001E_1B1B,
        _ => return None,
    })
}

/// Blends an optional existing leather `dyed_color` with one or more dye RGB
/// values using vanilla's average-and-max-channel-gain formula.
#[must_use]
pub(crate) fn blend_leather_color(existing: Option<i32>, dyes: &[i32]) -> i32 {
    let mut r_sum: i32 = 0;
    let mut g_sum: i32 = 0;
    let mut b_sum: i32 = 0;
    let mut max_sum: i32 = 0;
    let mut count: i32 = 0;

    let mut add = |rgb: i32| {
        let r = (rgb >> 16) & 0xFF;
        let g = (rgb >> 8) & 0xFF;
        let b = rgb & 0xFF;
        r_sum += r;
        g_sum += g;
        b_sum += b;
        max_sum += r.max(g).max(b);
        count += 1;
    };

    if let Some(color) = existing {
        add(color);
    }
    for &dye in dyes {
        add(dye);
    }
    if count == 0 {
        return 0;
    }

    let avg_r = r_sum / count;
    let avg_g = g_sum / count;
    let avg_b = b_sum / count;
    let avg_max = max_sum as f32 / count as f32;
    let max_of_avg = avg_r.max(avg_g).max(avg_b) as f32;
    let (r, g, b) = if max_of_avg > 0.0 {
        let gain = avg_max / max_of_avg;
        (
            (avg_r as f32 * gain) as i32,
            (avg_g as f32 * gain) as i32,
            (avg_b as f32 * gain) as i32,
        )
    } else {
        (avg_r, avg_g, avg_b)
    };
    ((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF)
}

impl Recipes {
    pub(super) fn match_special(
        &self,
        width: usize,
        height: usize,
        grid: &[Option<ItemStack>],
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<CraftMatch> {
        if let Some(result) = self.match_imbue(width, height, grid, non_empty, items) {
            // Verified on official 26.3: lingering_potion leaves no glass bottle behind.
            return Some(CraftMatch {
                result,
                remaining: vec![None; grid.len()],
            });
        }

        if let Some(result) = self.match_dye(non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(result) = self.match_repair(non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(result) = self.match_firework_star(non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(result) = self.match_firework_star_fade(non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(result) = self.match_firework_rocket(non_empty, items) {
            return Some(CraftMatch {
                result,
                remaining: default_remainders(grid, items),
            });
        }

        if let Some(matched) = self.match_book_cloning(grid.len(), non_empty, items) {
            return Some(matched);
        }

        None
    }

    fn match_imbue(
        &self,
        width: usize,
        height: usize,
        grid: &[Option<ItemStack>],
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        if self.imbue.is_empty() || width != 3 || height != 3 || non_empty.len() != 9 {
            return None;
        }
        let center = grid[4].as_ref()?;
        for recipe in &self.imbue {
            if !recipe.source.matches(center.item()) {
                continue;
            }
            let outer_ok = grid.iter().enumerate().all(|(i, slot)| {
                i == 4
                    || slot
                        .as_ref()
                        .is_some_and(|s| recipe.material.matches(s.item()))
            });
            if !outer_ok {
                continue;
            }
            let mut components = ItemComponents::new();
            if let Some(potion) = center.components().potion() {
                components.set_potion(Some(potion.to_owned())).ok()?;
            }
            return build_stack(&recipe.result_id, recipe.result_count, components, items);
        }
        None
    }

    fn match_dye(&self, non_empty: &[(usize, &ItemStack)], items: &ItemTable) -> Option<ItemStack> {
        if self.dye.is_empty() || non_empty.len() < 2 {
            return None;
        }
        let mut target_stack: Option<&ItemStack> = None;
        let mut recipe_idx: Option<usize> = None;
        let mut dye_colors: Vec<i32> = Vec::new();

        for &(_, stack) in non_empty {
            if let Some(&idx) = self.dye_targets.get(stack.item()) {
                if target_stack.is_some() {
                    return None;
                }
                target_stack = Some(stack);
                recipe_idx = Some(idx);
            } else {
                dye_colors.push(leather_dye_rgb(stack.item())?);
            }
        }

        let target = target_stack?;
        let recipe = &self.dye[recipe_idx?];
        if dye_colors.is_empty() {
            return None;
        }
        if !non_empty
            .iter()
            .all(|(_, s)| std::ptr::eq(*s, target) || recipe.dye.matches(s.item()))
        {
            return None;
        }

        let new_rgb = blend_leather_color(target.components().dyed_color(), &dye_colors);
        let mut components = target.components().clone();
        components.set_dyed_color(Some(new_rgb));
        build_stack(&recipe.result_id, 1, components, items)
    }

    fn match_repair(
        &self,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        if !self.repair_item || non_empty.len() != 2 {
            return None;
        }
        let (_, first) = non_empty[0];
        let (_, second) = non_empty[1];
        if first.item() != second.item() {
            return None;
        }
        let max_damage = items.max_damage(first.item())?;
        let rem1 = max_damage.saturating_sub(first.components().damage().unwrap_or(0));
        let rem2 = max_damage.saturating_sub(second.components().damage().unwrap_or(0));
        let bonus = max_damage * REPAIR_BONUS_PERCENT / 100;
        let new_damage = max_damage.saturating_sub(rem1.saturating_add(rem2).saturating_add(bonus));

        let mut curses: BTreeMap<String, u8> = BTreeMap::new();
        for stack in [first, second] {
            for (ench, &level) in stack.components().enchantments() {
                if self.curse_enchantments.contains(ench) {
                    let entry = curses.entry(ench.clone()).or_insert(level);
                    *entry = (*entry).max(level);
                }
            }
        }

        let mut components = ItemComponents::new();
        if new_damage > 0 {
            components.set_damage(Some(new_damage));
        }
        if !curses.is_empty() {
            components.set_enchantments(curses).ok()?;
        }
        build_stack(first.item(), 1, components, items)
    }

    fn match_firework_star(
        &self,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        let recipe = self.firework_star.as_ref()?;
        if non_empty.len() < 2 {
            return None;
        }
        let mut has_fuel = false;
        let mut shape: Option<FireworkShape> = None;
        let mut has_trail = false;
        let mut has_twinkle = false;
        let mut colors: Vec<i32> = Vec::new();

        for &(_, stack) in non_empty {
            let name = stack.item();
            if recipe.fuel.matches(name) {
                if has_fuel {
                    return None;
                }
                has_fuel = true;
            } else if recipe.dye.matches(name) {
                colors.push(firework_dye_rgb(name)?);
            } else if recipe.trail.matches(name) {
                if has_trail {
                    return None;
                }
                has_trail = true;
            } else if recipe.twinkle.matches(name) {
                if has_twinkle {
                    return None;
                }
                has_twinkle = true;
            } else if let Some((found_shape, _)) =
                recipe.shapes.iter().find(|(_, ing)| ing.matches(name))
            {
                if shape.is_some() {
                    return None;
                }
                shape = Some(*found_shape);
            } else {
                return None;
            }
        }

        if !has_fuel || colors.is_empty() {
            return None;
        }
        let components = ItemComponents::new().with_firework_explosion(FireworkExplosion {
            shape: shape.unwrap_or(FireworkShape::SmallBall),
            colors,
            fade_colors: Vec::new(),
            has_trail,
            has_twinkle,
        });
        build_stack(&recipe.result_id, 1, components, items)
    }

    fn match_firework_star_fade(
        &self,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        let recipe = self.firework_star_fade.as_ref()?;
        if non_empty.len() < 2 {
            return None;
        }
        let mut target: Option<&ItemStack> = None;
        let mut fade_colors: Vec<i32> = Vec::new();

        for &(_, stack) in non_empty {
            let name = stack.item();
            if recipe.target.matches(name) {
                if target.is_some() {
                    return None;
                }
                target = Some(stack);
            } else if recipe.dye.matches(name) {
                fade_colors.push(firework_dye_rgb(name)?);
            } else {
                return None;
            }
        }

        let target = target?;
        if fade_colors.is_empty() {
            return None;
        }
        let mut explosion = target.components().firework_explosion()?.clone();
        explosion.fade_colors = fade_colors;
        let mut components = target.components().clone();
        components.set_firework_explosion(Some(explosion));
        build_stack(target.item(), 1, components, items)
    }

    fn match_firework_rocket(
        &self,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<ItemStack> {
        let recipe = self.firework_rocket.as_ref()?;
        if non_empty.len() < 2 {
            return None;
        }
        let mut has_shell = false;
        let mut fuel_count: usize = 0;
        let mut explosions: Vec<FireworkExplosion> = Vec::new();

        for &(_, stack) in non_empty {
            let name = stack.item();
            if recipe.shell.matches(name) {
                if has_shell {
                    return None;
                }
                has_shell = true;
            } else if recipe.fuel.matches(name) {
                fuel_count += 1;
                if fuel_count > MAX_ROCKET_FUEL {
                    return None;
                }
            } else if recipe.star.matches(name) {
                if let Some(explosion) = stack.components().firework_explosion() {
                    explosions.push(explosion.clone());
                }
            } else {
                return None;
            }
        }

        if !has_shell || fuel_count == 0 {
            return None;
        }
        let flight_duration = fuel_count as u8;
        let mut components = ItemComponents::new();
        // Default component on minecraft:firework_rocket is {flight_duration: 1, explosions: []};
        // omit it when matching the default, as the official 26.3 server does.
        if !(flight_duration == 1 && explosions.is_empty()) {
            components.set_fireworks(Some(Fireworks {
                flight_duration,
                explosions,
            }));
        }
        build_stack(&recipe.result_id, recipe.result_count, components, items)
    }

    fn match_book_cloning(
        &self,
        grid_len: usize,
        non_empty: &[(usize, &ItemStack)],
        items: &ItemTable,
    ) -> Option<CraftMatch> {
        let recipe = self.book_cloning.as_ref()?;
        if non_empty.len() < 2 {
            return None;
        }
        let mut source: Option<(usize, &ItemStack)> = None;
        let mut material_count: u16 = 0;

        for &(slot_idx, stack) in non_empty {
            let name = stack.item();
            if recipe.source.matches(name) {
                if source.is_some() {
                    return None;
                }
                source = Some((slot_idx, stack));
            } else if recipe.material.matches(name) {
                material_count = material_count.saturating_add(1);
            } else {
                return None;
            }
        }

        let (source_slot, source_stack) = source?;
        if material_count == 0 {
            return None;
        }
        let content = source_stack.components().written_book_content()?;
        if content.generation > MAX_CLONEABLE_BOOK_GENERATION {
            return None;
        }

        let mut cloned_content = content.clone();
        cloned_content.generation += 1;
        let mut result_components = source_stack.components().clone();
        result_components.set_written_book_content(Some(cloned_content));
        let result = build_stack(
            source_stack.item(),
            material_count,
            result_components,
            items,
        )?;

        let mut remaining = vec![None; grid_len];
        remaining[source_slot] = build_stack(
            source_stack.item(),
            1,
            source_stack.components().clone(),
            items,
        );
        Some(CraftMatch { result, remaining })
    }
}
