//! Unit tests for the crafting recipe loader and pure matcher, including
//! measured official 26.3 values for every special recipe.
//!
//! Why: a recipe that matches wrongly makes items from nothing.

use std::path::PathBuf;

use super::special::{blend_leather_color, firework_dye_rgb, leather_dye_rgb};
use super::*;
use crate::item::{
    FireworkExplosion, FireworkShape, Fireworks, ItemComponents, SuspiciousStewEffect,
    TextComponent, WrittenBookContent, WrittenBookPage,
};

fn stack(item: &str, count: u16, max: u16) -> Option<ItemStack> {
    Some(ItemStack::try_new(item, count, max).unwrap())
}

fn temp_data_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustmc-recipes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("minecraft/recipe")).unwrap();
    std::fs::create_dir_all(dir.join("minecraft/tags/item")).unwrap();
    std::fs::create_dir_all(dir.join("minecraft/tags/enchantment")).unwrap();
    dir
}

fn write_json(dir: &std::path::Path, rel: &str, body: &str) {
    let path = dir.join("minecraft").join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, body).unwrap();
}

#[test]
fn shaped_matches_any_position_and_horizontal_mirror_with_tags() {
    let dir = temp_data_dir("shaped");
    write_json(
        &dir,
        "tags/item/planks.json",
        r#"{"values":["minecraft:oak_planks","minecraft:spruce_planks"]}"#,
    );
    write_json(
        &dir,
        "recipe/wooden_axe.json",
        r##"{
            "type": "minecraft:crafting_shaped",
            "pattern": ["XX", "X#", " #"],
            "key": {"X": "#minecraft:planks", "#": "minecraft:stick"},
            "result": {"id": "minecraft:wooden_axe", "count": 1}
        }"##,
    );
    write_json(
        &dir,
        "recipe/torch.json",
        r##"{
            "type": "minecraft:crafting_shaped",
            "pattern": ["X", "#"],
            "key": {"X": ["minecraft:coal", "minecraft:charcoal"], "#": "minecraft:stick"},
            "result": {"id": "minecraft:torch", "count": 4}
        }"##,
    );
    let recipes = Recipes::load(&dir).unwrap();
    let items = ItemTable::from_pairs(&[
        ("minecraft:wooden_axe", 1),
        ("minecraft:torch", 64),
        ("minecraft:oak_planks", 64),
        ("minecraft:spruce_planks", 64),
        ("minecraft:stick", 64),
        ("minecraft:coal", 64),
        ("minecraft:charcoal", 64),
    ]);

    // Normal orientation on the left side of 3x3
    let normal = [
        stack("minecraft:oak_planks", 1, 64),
        stack("minecraft:spruce_planks", 1, 64),
        None,
        stack("minecraft:oak_planks", 1, 64),
        stack("minecraft:stick", 1, 64),
        None,
        None,
        stack("minecraft:stick", 1, 64),
        None,
    ];
    let m = recipes.craft_3x3(&normal, &items).unwrap();
    assert_eq!(m.result.item(), "minecraft:wooden_axe");
    assert_eq!(m.result.count(), 1);

    // Horizontally mirrored on the right side of 3x3
    let mirrored = [
        None,
        stack("minecraft:oak_planks", 1, 64),
        stack("minecraft:oak_planks", 1, 64),
        None,
        stack("minecraft:stick", 1, 64),
        stack("minecraft:spruce_planks", 1, 64),
        None,
        stack("minecraft:stick", 1, 64),
        None,
    ];
    let m2 = recipes.craft_3x3(&mirrored, &items).unwrap();
    assert_eq!(m2.result.item(), "minecraft:wooden_axe");

    // 1x2 torch in bottom-right of 2x2 using charcoal alternative
    let torch_2x2 = [
        None,
        stack("minecraft:charcoal", 1, 64),
        None,
        stack("minecraft:stick", 1, 64),
    ];
    let mt = recipes.craft_2x2(&torch_2x2, &items).unwrap();
    assert_eq!(mt.result.item(), "minecraft:torch");
    assert_eq!(mt.result.count(), 4);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shapeless_handles_overlapping_tags_components_and_remainders() {
    let dir = temp_data_dir("shapeless");
    write_json(
        &dir,
        "tags/item/mushrooms.json",
        r#"{"values":["minecraft:red_mushroom","minecraft:brown_mushroom"]}"#,
    );
    write_json(
        &dir,
        "recipe/suspicious_stew_from_poppy.json",
        r##"{
            "type": "minecraft:crafting_shapeless",
            "ingredients": ["minecraft:bowl", "#minecraft:mushrooms", "minecraft:red_mushroom", "minecraft:poppy"],
            "result": {
                "id": "minecraft:suspicious_stew",
                "components": {
                    "minecraft:suspicious_stew_effects": [{"id": "minecraft:night_vision", "duration": 100}]
                }
            }
        }"##,
    );
    write_json(
        &dir,
        "recipe/sugar_from_honey_bottle.json",
        r#"{
            "type": "minecraft:crafting_shapeless",
            "ingredients": ["minecraft:honey_bottle"],
            "result": {"id": "minecraft:sugar", "count": 3}
        }"#,
    );
    let recipes = Recipes::load(&dir).unwrap();
    let items = ItemTable::from_pairs(&[
        ("minecraft:suspicious_stew", 1),
        ("minecraft:sugar", 64),
        ("minecraft:glass_bottle", 64),
    ]);

    // Put red_mushroom BEFORE brown_mushroom to verify exact bipartite matching
    // (greedy matching would consume red_mushroom for #mushrooms and fail!).
    let stew_grid = [
        stack("minecraft:red_mushroom", 1, 64),
        stack("minecraft:brown_mushroom", 1, 64),
        stack("minecraft:bowl", 1, 64),
        stack("minecraft:poppy", 1, 64),
    ];
    let matched = recipes.craft_2x2(&stew_grid, &items).unwrap();
    assert_eq!(matched.result.item(), "minecraft:suspicious_stew");
    assert_eq!(
        matched.result.components().suspicious_stew_effects(),
        &[SuspiciousStewEffect::try_new("minecraft:night_vision", 100).unwrap()]
    );

    // Honey bottle leaves a glass bottle behind in the same slot.
    let honey_grid = [None, stack("minecraft:honey_bottle", 1, 16), None, None];
    let sugar = recipes.craft_2x2(&honey_grid, &items).unwrap();
    assert_eq!(sugar.result.item(), "minecraft:sugar");
    assert_eq!(sugar.result.count(), 3);
    assert!(sugar.remaining[0].is_none());
    assert_eq!(
        sugar.remaining[1].as_ref().map(ItemStack::item),
        Some("minecraft:glass_bottle")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn transmute_preserves_components_rejects_same_color_and_clones_maps() {
    let dir = temp_data_dir("transmute");
    write_json(
        &dir,
        "tags/item/bundles.json",
        r#"{"values":["minecraft:bundle","minecraft:black_bundle","minecraft:red_bundle"]}"#,
    );
    write_json(
        &dir,
        "tags/item/clonable_maps.json",
        r#"{"values":["minecraft:filled_map"]}"#,
    );
    write_json(
        &dir,
        "recipe/red_bundle.json",
        r##"{
            "type": "minecraft:crafting_transmute",
            "input": "#minecraft:bundles",
            "material": "minecraft:red_dye",
            "result": {"id": "minecraft:red_bundle"}
        }"##,
    );
    write_json(
        &dir,
        "recipe/black_bundle.json",
        r##"{
            "type": "minecraft:crafting_transmute",
            "input": "#minecraft:bundles",
            "material": "minecraft:black_dye",
            "result": {"id": "minecraft:black_bundle"}
        }"##,
    );
    write_json(
        &dir,
        "recipe/map_cloning.json",
        r##"{
            "type": "minecraft:crafting_transmute",
            "input": "#minecraft:clonable_maps",
            "material": "minecraft:map",
            "material_count": {"min": 1, "max": 8},
            "add_material_count_to_result": true,
            "result": {}
        }"##,
    );
    let recipes = Recipes::load(&dir).unwrap();
    let items = ItemTable::from_pairs(&[
        ("minecraft:red_bundle", 1),
        ("minecraft:black_bundle", 1),
        ("minecraft:filled_map", 64),
    ]);

    // Same color -> None (measured on official 26.3)
    let same = [
        stack("minecraft:black_bundle", 1, 1),
        stack("minecraft:black_dye", 1, 64),
        None,
        None,
    ];
    assert!(recipes.craft_2x2(&same, &items).is_none());

    // Different color preserves custom_name
    let named_bag = ItemStack::try_new("minecraft:black_bundle", 1, 1)
        .unwrap()
        .with_components(ItemComponents::new().with_custom_name("Bag"))
        .unwrap();
    let diff = [
        Some(named_bag),
        stack("minecraft:red_dye", 1, 64),
        None,
        None,
    ];
    let dyed = recipes.craft_2x2(&diff, &items).unwrap();
    assert_eq!(dyed.result.item(), "minecraft:red_bundle");
    assert_eq!(dyed.result.components().custom_name(), Some("Bag"));

    // Map cloning: 1 filled_map[map_id=7] + 2 map -> filled_map[map_id=7] x3
    let filled = ItemStack::try_new("minecraft:filled_map", 1, 64)
        .unwrap()
        .with_components(ItemComponents::new().with_map_id(7))
        .unwrap();
    let maps = [
        Some(filled),
        stack("minecraft:map", 1, 64),
        stack("minecraft:map", 1, 64),
        None,
    ];
    let cloned = recipes.craft_2x2(&maps, &items).unwrap();
    assert_eq!(cloned.result.item(), "minecraft:filled_map");
    assert_eq!(cloned.result.count(), 3);
    assert_eq!(cloned.result.components().map_id(), Some(7));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn special_recipes_match_measured_official_26_3_outputs() {
    let dir = temp_data_dir("special");
    write_json(
        &dir,
        "tags/item/dyes.json",
        r#"{"values":["minecraft:red_dye","minecraft:blue_dye","minecraft:green_dye"]}"#,
    );
    write_json(
        &dir,
        "tags/item/skulls.json",
        r#"{"values":["minecraft:skeleton_skull"]}"#,
    );
    write_json(
        &dir,
        "tags/item/book_cloning_target.json",
        r#"{"values":["minecraft:writable_book"]}"#,
    );
    write_json(
        &dir,
        "tags/enchantment/curse.json",
        r#"{"values":["minecraft:binding_curse","minecraft:vanishing_curse"]}"#,
    );
    write_json(
        &dir,
        "recipe/repair_item.json",
        r#"{"type":"minecraft:crafting_special_repairitem"}"#,
    );
    write_json(
        &dir,
        "recipe/leather_helmet_dyed.json",
        r##"{"type":"minecraft:crafting_dye","target":"minecraft:leather_helmet","dye":"#minecraft:dyes","result":{"id":"minecraft:leather_helmet"}}"##,
    );
    write_json(
        &dir,
        "recipe/firework_star.json",
        r##"{"type":"minecraft:crafting_special_firework_star","fuel":"minecraft:gunpowder","dye":"#minecraft:dyes","shapes":{"burst":"minecraft:feather","creeper":"#minecraft:skulls","large_ball":"minecraft:fire_charge","star":"minecraft:gold_nugget"},"trail":"minecraft:diamond","twinkle":"minecraft:glowstone_dust","result":{"id":"minecraft:firework_star"}}"##,
    );
    write_json(
        &dir,
        "recipe/firework_star_fade.json",
        r##"{"type":"minecraft:crafting_special_firework_star_fade","target":"minecraft:firework_star","dye":"#minecraft:dyes","result":{"id":"minecraft:firework_star"}}"##,
    );
    write_json(
        &dir,
        "recipe/firework_rocket.json",
        r##"{"type":"minecraft:crafting_special_firework_rocket","shell":"minecraft:paper","fuel":"minecraft:gunpowder","star":"minecraft:firework_star","result":{"id":"minecraft:firework_rocket","count":3}}"##,
    );
    write_json(
        &dir,
        "recipe/book_cloning.json",
        r##"{"type":"minecraft:crafting_special_bookcloning","source":"minecraft:written_book","material":"#minecraft:book_cloning_target","result":{"id":"minecraft:written_book"}}"##,
    );
    write_json(
        &dir,
        "recipe/tipped_arrow.json",
        r#"{"type":"minecraft:crafting_imbue","source":"minecraft:lingering_potion","material":"minecraft:arrow","result":{"id":"minecraft:tipped_arrow","count":8}}"#,
    );

    let recipes = Recipes::load(&dir).unwrap();
    let items = ItemTable::from_damage_triples(&[
        ("minecraft:iron_pickaxe", 1, Some(250)),
        ("minecraft:diamond_sword", 1, Some(1561)),
        ("minecraft:leather_helmet", 1, Some(55)),
        ("minecraft:firework_star", 64, None),
        ("minecraft:firework_rocket", 64, None),
        ("minecraft:written_book", 16, None),
        ("minecraft:tipped_arrow", 64, None),
    ]);

    // 1. Repair iron pickaxes: 200 + 200 -> damage 138 (official 26.3: 03 8a 01)
    let p1 = ItemStack::try_new("minecraft:iron_pickaxe", 1, 1)
        .unwrap()
        .with_components(ItemComponents::new().with_damage(200))
        .unwrap();
    let rep = recipes
        .craft_2x2(&[Some(p1.clone()), Some(p1), None, None], &items)
        .unwrap();
    assert_eq!(rep.result.components().damage(), Some(138));

    // Repair diamond swords: 1000 + 1000 -> damage 361 (official 26.3: 03 e9 02)
    let s1 = ItemStack::try_new("minecraft:diamond_sword", 1, 1)
        .unwrap()
        .with_components(ItemComponents::new().with_damage(1000))
        .unwrap();
    let rep_s = recipes
        .craft_2x2(&[Some(s1.clone()), Some(s1), None, None], &items)
        .unwrap();
    assert_eq!(rep_s.result.components().damage(), Some(361));

    // Repair keeps curses, strips normal enchantments & custom_name
    let c1 = ItemStack::try_new("minecraft:iron_pickaxe", 1, 1)
        .unwrap()
        .with_components(
            ItemComponents::new()
                .with_damage(100)
                .with_custom_name("Old")
                .with_enchantment("minecraft:efficiency", 3)
                .unwrap()
                .with_enchantment("minecraft:vanishing_curse", 1)
                .unwrap(),
        )
        .unwrap();
    let c2 = ItemStack::try_new("minecraft:iron_pickaxe", 1, 1)
        .unwrap()
        .with_components(
            ItemComponents::new()
                .with_damage(150)
                .with_enchantment("minecraft:unbreaking", 2)
                .unwrap()
                .with_enchantment("minecraft:binding_curse", 1)
                .unwrap(),
        )
        .unwrap();
    let rep_c = recipes
        .craft_2x2(&[Some(c1), Some(c2), None, None], &items)
        .unwrap();
    assert_eq!(rep_c.result.components().damage(), None);
    assert_eq!(rep_c.result.components().custom_name(), None);
    assert_eq!(rep_c.result.components().enchantments().len(), 2);
    assert_eq!(
        rep_c
            .result
            .components()
            .enchantments()
            .get("minecraft:binding_curse"),
        Some(&1)
    );
    assert_eq!(
        rep_c
            .result
            .components()
            .enchantments()
            .get("minecraft:vanishing_curse"),
        Some(&1)
    );

    // 2. Leather dyeing: red + blue -> 0x00AD5398 (official 26.3)
    assert_eq!(
        blend_leather_color(
            None,
            &[
                leather_dye_rgb("minecraft:red_dye").unwrap(),
                leather_dye_rgb("minecraft:blue_dye").unwrap(),
            ]
        ),
        0x00AD_5398
    );
    let dyed = recipes
        .craft_2x2(
            &[
                stack("minecraft:leather_helmet", 1, 1),
                stack("minecraft:red_dye", 1, 64),
                stack("minecraft:blue_dye", 1, 64),
                None,
            ],
            &items,
        )
        .unwrap();
    assert_eq!(dyed.result.components().dyed_color(), Some(0x00AD_5398));

    // 3. Firework star, fade, and rocket (official 26.3 measurements)
    let star_grid = [
        stack("minecraft:gunpowder", 1, 64),
        stack("minecraft:red_dye", 1, 64),
        stack("minecraft:feather", 1, 64),
        stack("minecraft:diamond", 1, 64),
        stack("minecraft:glowstone_dust", 1, 64),
        None,
        None,
        None,
        None,
    ];
    let star = recipes.craft_3x3(&star_grid, &items).unwrap().result;
    assert_eq!(
        star.components().firework_explosion(),
        Some(&FireworkExplosion {
            shape: FireworkShape::Burst,
            colors: vec![firework_dye_rgb("minecraft:red_dye").unwrap()],
            fade_colors: vec![],
            has_trail: true,
            has_twinkle: true,
        })
    );

    let faded = recipes
        .craft_2x2(
            &[
                Some(star.clone()),
                stack("minecraft:blue_dye", 1, 64),
                stack("minecraft:green_dye", 1, 64),
                None,
            ],
            &items,
        )
        .unwrap()
        .result;
    assert_eq!(
        faded.components().firework_explosion().unwrap().fade_colors,
        vec![0x0025_3192, 0x003B_511A]
    );

    // Rocket with 1 gunpowder & no star has default (empty) component patch
    let plain_rocket = recipes
        .craft_2x2(
            &[
                stack("minecraft:paper", 1, 64),
                stack("minecraft:gunpowder", 1, 64),
                None,
                None,
            ],
            &items,
        )
        .unwrap()
        .result;
    assert_eq!(plain_rocket.count(), 3);
    assert!(plain_rocket.components().is_empty());

    // Rocket with 2 gunpowder + 1 star carries flight_duration=2 and explosion
    let fancy_rocket = recipes
        .craft_2x2(
            &[
                stack("minecraft:paper", 1, 64),
                stack("minecraft:gunpowder", 1, 64),
                stack("minecraft:gunpowder", 1, 64),
                Some(star.clone()),
            ],
            &items,
        )
        .unwrap()
        .result;
    assert_eq!(
        fancy_rocket.components().fireworks(),
        Some(&Fireworks {
            flight_duration: 2,
            explosions: vec![star.components().firework_explosion().unwrap().clone()],
        })
    );

    // 4. Book cloning: gen 0 + 2 writable -> 2 copies at gen 1, original stays behind
    let book0 = ItemStack::try_new("minecraft:written_book", 1, 16)
        .unwrap()
        .with_components(
            ItemComponents::new().with_written_book_content(WrittenBookContent {
                raw_title: "Hi".to_owned(),
                filtered_title: None,
                author: "Steve".to_owned(),
                generation: 0,
                pages: vec![WrittenBookPage {
                    raw: TextComponent::literal("Page1"),
                    filtered: None,
                }],
                resolved: false,
            }),
        )
        .unwrap();
    let cloned_book = recipes
        .craft_2x2(
            &[
                Some(book0.clone()),
                stack("minecraft:writable_book", 1, 1),
                stack("minecraft:writable_book", 1, 1),
                None,
            ],
            &items,
        )
        .unwrap();
    assert_eq!(cloned_book.result.count(), 2);
    assert_eq!(
        cloned_book
            .result
            .components()
            .written_book_content()
            .unwrap()
            .generation,
        1
    );
    assert_eq!(cloned_book.remaining[0], Some(book0.clone()));
    assert!(cloned_book.remaining[1].is_none());

    // Generation 2 cannot be cloned
    let mut c2_book = book0.components().written_book_content().unwrap().clone();
    c2_book.generation = 2;
    let book2 = ItemStack::try_new("minecraft:written_book", 1, 16)
        .unwrap()
        .with_components(ItemComponents::new().with_written_book_content(c2_book))
        .unwrap();
    assert!(
        recipes
            .craft_2x2(
                &[
                    Some(book2),
                    stack("minecraft:writable_book", 1, 1),
                    None,
                    None
                ],
                &items,
            )
            .is_none()
    );

    // 5. Tipped arrows: 8 arrows around lingering_potion -> 8 tipped_arrow, no remainder
    let pot = ItemStack::try_new("minecraft:lingering_potion", 1, 1)
        .unwrap()
        .with_components(
            ItemComponents::new()
                .with_potion("minecraft:swiftness")
                .unwrap(),
        )
        .unwrap();
    let arr = stack("minecraft:arrow", 1, 64);
    let tipped_grid = [
        arr.clone(),
        arr.clone(),
        arr.clone(),
        arr.clone(),
        Some(pot),
        arr.clone(),
        arr.clone(),
        arr.clone(),
        arr,
    ];
    let tipped = recipes.craft_3x3(&tipped_grid, &items).unwrap();
    assert_eq!(tipped.result.item(), "minecraft:tipped_arrow");
    assert_eq!(tipped.result.count(), 8);
    assert_eq!(
        tipped.result.components().potion(),
        Some("minecraft:swiftness")
    );
    assert!(tipped.remaining.iter().all(Option::is_none));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Loads all official 26.3 recipes from `RUSTMC_OFFICIAL_DATA` (when set),
/// verifies every crafting recipe loads and evaluates cleanly, and optionally
/// writes a JSON evaluation dump to `RUSTMC_RECIPE_DUMP` for live comparison
/// against the official 26.3 server.
#[test]
#[ignore = "needs RUSTMC_OFFICIAL_DATA, the directory holding data/ and reports/"]
fn official_26_3_recipes_load_and_evaluate() {
    let root = PathBuf::from(std::env::var("RUSTMC_OFFICIAL_DATA").expect("RUSTMC_OFFICIAL_DATA"));
    let recipes = Recipes::load(&root.join("data")).expect("load official recipes");
    let items = ItemTable::load(&root.join("reports/minecraft/components/item"))
        .expect("load official items");
    assert!(
        recipes.shaped.len() > 800,
        "shaped={}",
        recipes.shaped.len()
    );
    assert!(
        recipes.shapeless.len() > 350,
        "shapeless={}",
        recipes.shapeless.len()
    );

    let mut cases = Vec::new();
    // Every shaped recipe
    for r in &recipes.shaped {
        let mut grid: [Option<ItemStack>; 9] = Default::default();
        let mut grid_names = vec![serde_json::Value::Null; 9];
        for row in 0..r.height {
            for col in 0..r.width {
                if let Some(ing) = &r.cells[row * r.width + col] {
                    let item = ing.iter().next().unwrap();
                    let max = items.max_stack(item).unwrap_or(64);
                    grid[row * 3 + col] = Some(ItemStack::try_new(item, 1, max).unwrap());
                    grid_names[row * 3 + col] = serde_json::json!(item);
                }
            }
        }
        let m = recipes
            .craft_3x3(&grid, &items)
            .unwrap_or_else(|| panic!("shaped {} failed to match its own grid", r.name));
        cases.push(serde_json::json!({
            "name": r.name,
            "kind": "shaped",
            "grid": grid_names,
            "result_id": m.result.item(),
            "result_count": m.result.count(),
            "stew": m.result.components().suspicious_stew_effects().iter()
                .map(|e| serde_json::json!({"id": e.id(), "duration": e.duration_ticks()}))
                .collect::<Vec<_>>(),
            "remaining": m.remaining.iter().map(|s| s.as_ref().map(|x| x.item())).collect::<Vec<_>>(),
        }));
    }
    // Every shapeless recipe
    for r in &recipes.shapeless {
        let mut grid: [Option<ItemStack>; 9] = Default::default();
        let mut grid_names = vec![serde_json::Value::Null; 9];
        for (i, ing) in r.ingredients.iter().enumerate() {
            let item = ing.iter().next().unwrap();
            let max = items.max_stack(item).unwrap_or(64);
            grid[i] = Some(ItemStack::try_new(item, 1, max).unwrap());
            grid_names[i] = serde_json::json!(item);
        }
        let m = recipes
            .craft_3x3(&grid, &items)
            .unwrap_or_else(|| panic!("shapeless {} failed to match its own grid", r.name));
        cases.push(serde_json::json!({
            "name": r.name,
            "kind": "shapeless",
            "grid": grid_names,
            "result_id": m.result.item(),
            "result_count": m.result.count(),
            "stew": m.result.components().suspicious_stew_effects().iter()
                .map(|e| serde_json::json!({"id": e.id(), "duration": e.duration_ticks()}))
                .collect::<Vec<_>>(),
            "remaining": m.remaining.iter().map(|s| s.as_ref().map(|x| x.item())).collect::<Vec<_>>(),
        }));
    }
    // Every transmute recipe (using an input item different from result_id)
    for r in &recipes.transmute {
        let input_item = r
            .input
            .iter()
            .find(|&cand| r.result_id.as_deref() != Some(cand))
            .unwrap();
        let mat_item = r.material.iter().next().unwrap();
        let mut grid: [Option<ItemStack>; 9] = Default::default();
        let mut grid_names = vec![serde_json::Value::Null; 9];
        let in_max = items.max_stack(input_item).unwrap_or(64);
        let mat_max = items.max_stack(mat_item).unwrap_or(64);
        let mut in_stack = ItemStack::try_new(input_item, 1, in_max).unwrap();
        if input_item == "minecraft:filled_map" {
            in_stack = in_stack
                .with_components(ItemComponents::new().with_map_id(7))
                .unwrap();
        }
        grid[0] = Some(in_stack);
        grid[1] = Some(ItemStack::try_new(mat_item, 1, mat_max).unwrap());
        grid_names[0] = serde_json::json!(input_item);
        grid_names[1] = serde_json::json!(mat_item);
        let m = recipes
            .craft_3x3(&grid, &items)
            .unwrap_or_else(|| panic!("transmute {} failed to match its own grid", r.name));
        cases.push(serde_json::json!({
            "name": r.name,
            "kind": "transmute",
            "grid": grid_names,
            "result_id": m.result.item(),
            "result_count": m.result.count(),
            "map_id": m.result.components().map_id(),
            "remaining": m.remaining.iter().map(|s| s.as_ref().map(|x| x.item())).collect::<Vec<_>>(),
        }));
    }
    // Every crafting_dye recipe (with red_dye)
    for r in &recipes.dye {
        let target = r.target.iter().next().unwrap();
        let mut grid: [Option<ItemStack>; 9] = Default::default();
        grid[0] =
            Some(ItemStack::try_new(target, 1, items.max_stack(target).unwrap_or(1)).unwrap());
        grid[1] = Some(ItemStack::try_new("minecraft:red_dye", 1, 64).unwrap());
        let m = recipes.craft_3x3(&grid, &items).unwrap();
        cases.push(serde_json::json!({
            "name": format!("dye_{target}"),
            "kind": "dye",
            "grid": [target, "minecraft:red_dye", null, null, null, null, null, null, null],
            "result_id": m.result.item(),
            "result_count": m.result.count(),
            "dyed_color": m.result.components().dyed_color(),
        }));
    }
    // Imbue (tipped_arrow with swiftness)
    {
        let mut grid: [Option<ItemStack>; 9] = Default::default();
        for (i, slot) in grid.iter_mut().enumerate() {
            if i == 4 {
                *slot = Some(
                    ItemStack::try_new("minecraft:lingering_potion", 1, 1)
                        .unwrap()
                        .with_components(
                            ItemComponents::new()
                                .with_potion("minecraft:swiftness")
                                .unwrap(),
                        )
                        .unwrap(),
                );
            } else {
                *slot = Some(ItemStack::try_new("minecraft:arrow", 1, 64).unwrap());
            }
        }
        let m = recipes.craft_3x3(&grid, &items).unwrap();
        cases.push(serde_json::json!({
            "name": "minecraft:tipped_arrow",
            "kind": "imbue",
            "grid": ["minecraft:arrow","minecraft:arrow","minecraft:arrow","minecraft:arrow","minecraft:lingering_potion","minecraft:arrow","minecraft:arrow","minecraft:arrow","minecraft:arrow"],
            "result_id": m.result.item(),
            "result_count": m.result.count(),
            "potion": m.result.components().potion(),
        }));
    }

    if let Ok(dump) = std::env::var("RUSTMC_RECIPE_DUMP") {
        std::fs::write(&dump, serde_json::to_string(&cases).unwrap()).expect("write dump");
    }
    eprintln!(
        "Loaded {} active crafting recipes (skipped {} unmodeled special), verified {} cases",
        recipes.len(),
        recipes.skipped_special.len(),
        cases.len()
    );
}

#[test]
fn crafting_categories_name_their_recipe_book_entries() {
    // The four crafting entries of `minecraft:recipe_book_category` in the
    // 26.3 registries report.
    let tab =
        |json: &str| load::parse_crafting_category(&serde_json::from_str(json).expect("json"));
    assert_eq!(
        tab(r#"{"category":"building"}"#),
        "minecraft:crafting_building_blocks"
    );
    assert_eq!(
        tab(r#"{"category":"redstone"}"#),
        "minecraft:crafting_redstone"
    );
    assert_eq!(
        tab(r#"{"category":"equipment"}"#),
        "minecraft:crafting_equipment"
    );
    assert_eq!(tab(r#"{"category":"misc"}"#), "minecraft:crafting_misc");
    assert_eq!(tab("{}"), "minecraft:crafting_misc");
}
