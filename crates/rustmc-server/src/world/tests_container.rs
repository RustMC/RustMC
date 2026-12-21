//! Unit tests for `world::container`: what each click does.
//!
//! Why: every kind of click must keep the number of items the same.

use super::container::*;
use crate::item::ItemStack;

const CHEST: Layout = Layout::Chest(27);
/// First hotbar slot of the player window.
const HOTBAR: usize = 36;

fn stack(item: &str, count: u16) -> Option<ItemStack> {
    let max = if item.contains("helmet") || item.contains("shield") {
        1
    } else {
        64
    };
    Some(ItemStack::try_new(format!("minecraft:{item}"), count, max).expect("stack"))
}

fn worn(item: &str) -> Option<EquipmentSlot> {
    match item {
        "minecraft:iron_helmet" | "minecraft:pumpkin" => Some(EquipmentSlot::Head),
        "minecraft:shield" => Some(EquipmentSlot::OffHand),
        _ => None,
    }
}

struct Test {
    window: Window<'static>,
    drag: Drag,
}

impl Test {
    fn new(layout: Layout, slots: &[(usize, Option<ItemStack>)]) -> Self {
        let mut window = Window {
            layout,
            slots: vec![None; layout.len()],
            hidden_off_hand: None,
            cursor: None,
            facts: Facts {
                worn: &worn,
                creative: false,
                reserved: &[],
                furnace: None,
            },
            thrown: Vec::new(),
        };
        for (slot, stack) in slots {
            window.slots[*slot].clone_from(stack);
        }
        Self {
            window,
            drag: Drag::default(),
        }
    }

    fn click(&mut self, slot: i16, button: i8, mode: u32) -> &mut Self {
        self.window
            .click(Click { slot, button, mode }, &mut self.drag);
        self
    }

    fn at(&self, slot: usize) -> Option<(&str, u16)> {
        describe(&self.window.slots[slot])
    }

    fn cursor(&self) -> Option<(&str, u16)> {
        describe(&self.window.cursor)
    }
}

fn describe(stack: &Option<ItemStack>) -> Option<(&str, u16)> {
    let stack = stack.as_ref()?;
    Some((stack.item().trim_start_matches("minecraft:"), stack.count()))
}

#[test]
fn left_click_moves_stacks_and_right_click_halves_and_single_items() {
    let mut test = Test::new(Layout::Player, &[(9, stack("stone", 7))]);
    test.click(9, 1, 0);
    assert_eq!(
        (test.at(9), test.cursor()),
        (Some(("stone", 3)), Some(("stone", 4)))
    );
    test.click(10, 1, 0).click(9, 0, 0);
    assert_eq!(test.at(10), Some(("stone", 1)));
    assert_eq!((test.at(9), test.cursor()), (Some(("stone", 6)), None));
}

#[test]
fn different_items_swap_and_full_stacks_keep_the_rest_on_the_cursor() {
    let slots = [
        (9, stack("stone", 60)),
        (10, stack("dirt", 5)),
        (11, stack("stone", 10)),
    ];
    let mut test = Test::new(Layout::Player, &slots);
    test.click(11, 0, 0).click(9, 0, 0);
    assert_eq!(
        (test.at(9), test.cursor()),
        (Some(("stone", 64)), Some(("stone", 6)))
    );
    test.click(10, 0, 0);
    assert_eq!(
        (test.at(10), test.cursor()),
        (Some(("stone", 6)), Some(("dirt", 5)))
    );
}

#[test]
fn clicks_outside_throw_one_item_or_all() {
    let mut test = Test::new(Layout::Player, &[(9, stack("stone", 5))]);
    test.click(9, 0, 0)
        .click(OUTSIDE, 1, 0)
        .click(OUTSIDE, 0, 0);
    let thrown: Vec<_> = test.window.thrown.iter().map(ItemStack::count).collect();
    assert_eq!((thrown, test.cursor()), (vec![1, 4], None));
}

#[test]
fn armor_slots_take_one_wearable_item_and_the_output_takes_nothing() {
    let slots = [(9, stack("stone", 5)), (10, stack("pumpkin", 3))];
    let mut test = Test::new(Layout::Player, &slots);
    test.click(9, 0, 0).click(5, 0, 0).click(0, 0, 0);
    assert_eq!(
        (test.at(5), test.at(0), test.cursor()),
        (None, None, Some(("stone", 5)))
    );
    test.click(9, 0, 0).click(10, 0, 0).click(5, 0, 0);
    assert_eq!(
        (test.at(5), test.cursor()),
        (Some(("pumpkin", 1)), Some(("pumpkin", 2)))
    );
}

#[test]
fn bound_armor_stays_on_except_in_creative() {
    let mut helmet = stack("iron_helmet", 1).expect("helmet");
    let curse = helmet
        .components_mut()
        .clone()
        .with_enchantment("minecraft:binding_curse", 1)
        .expect("curse");
    let helmet = helmet.with_components(curse).expect("cursed");
    let mut test = Test::new(Layout::Player, &[(5, Some(helmet))]);
    test.click(5, 0, 0)
        .click(5, 0, 1)
        .click(5, 0, 2)
        .click(5, 0, 4);
    assert!(test.at(5).is_some() && test.window.thrown.is_empty());
    test.window.facts.creative = true;
    test.click(5, 0, 0);
    assert_eq!(test.cursor(), Some(("iron_helmet", 1)));
}

#[test]
fn shift_click_puts_on_armor_then_moves_between_hotbar_and_main() {
    let slots = [
        (9, stack("iron_helmet", 1)),
        (10, stack("iron_helmet", 1)),
        (11, stack("shield", 1)),
        (HOTBAR + 2, stack("stone", 40)),
        (20, stack("stone", 30)),
    ];
    let mut test = Test::new(Layout::Player, &slots);
    test.click(9, 0, 1).click(10, 0, 1).click(11, 0, 1);
    assert_eq!(test.at(5), Some(("iron_helmet", 1)));
    assert_eq!(
        test.at(HOTBAR),
        Some(("iron_helmet", 1)),
        "the head is taken"
    );
    assert_eq!(test.at(45), Some(("shield", 1)));
    test.click(20, 0, 1);
    assert_eq!(test.at(HOTBAR + 2), Some(("stone", 64)), "tops up first");
    assert_eq!(
        test.at(HOTBAR + 1),
        Some(("stone", 6)),
        "then the first empty slot"
    );
    test.click(5, 0, 1);
    assert_eq!((test.at(5), test.at(9)), (None, Some(("iron_helmet", 1))));
}

#[test]
fn shift_click_wears_one_of_a_stack_and_moves_the_rest() {
    let slots = [
        (12, stack("pumpkin", 50)),
        (HOTBAR + 1, stack("pumpkin", 30)),
    ];
    let mut test = Test::new(Layout::Player, &slots);
    test.click(12, 0, 1);
    assert_eq!((test.at(5), test.at(12)), (Some(("pumpkin", 1)), None));
    assert_eq!(test.at(HOTBAR + 1), Some(("pumpkin", 64)));
    assert_eq!(test.at(HOTBAR), Some(("pumpkin", 15)));
}

#[test]
fn shift_click_fills_chests_from_the_front_and_players_from_the_back() {
    let mut test = Test::new(CHEST, &[(0, stack("stone", 64)), (30, stack("dirt", 9))]);
    test.click(0, 0, 1);
    assert_eq!(
        test.at(CHEST.len() - 1),
        Some(("stone", 64)),
        "last hotbar slot"
    );
    test.click(30, 0, 1);
    assert_eq!(test.at(0), Some(("dirt", 9)));
}

#[test]
fn number_keys_swap_with_the_hotbar_and_f_with_the_off_hand() {
    let slots = [(9, stack("stone", 5)), (HOTBAR + 1, stack("dirt", 2))];
    let mut test = Test::new(Layout::Player, &slots);
    test.click(9, 1, 2);
    assert_eq!(
        (test.at(9), test.at(HOTBAR + 1)),
        (Some(("dirt", 2)), Some(("stone", 5)))
    );
    test.click(9, OFF_HAND_BUTTON, 2);
    assert_eq!((test.at(9), test.at(45)), (None, Some(("dirt", 2))));
    // Stone cannot be worn.
    test.click(5, 1, 2);
    assert_eq!(
        (test.at(5), test.at(HOTBAR + 1)),
        (None, Some(("stone", 5)))
    );

    let mut chest = Test::new(CHEST, &[(3, stack("stone", 5))]);
    chest.window.hidden_off_hand = stack("shield", 1);
    chest.click(3, OFF_HAND_BUTTON, 2);
    assert_eq!(chest.at(3), Some(("shield", 1)));
    assert_eq!(describe(&chest.window.hidden_off_hand), Some(("stone", 5)));
}

#[test]
fn the_drop_key_throws_one_or_all_and_only_with_an_empty_cursor() {
    let mut test = Test::new(
        Layout::Player,
        &[(9, stack("stone", 5)), (10, stack("dirt", 1))],
    );
    test.click(9, 0, 4).click(9, 1, 4);
    let thrown: Vec<_> = test.window.thrown.iter().map(ItemStack::count).collect();
    assert_eq!((thrown, test.at(9)), (vec![1, 4], None));
    test.window.cursor = stack("stone", 1);
    test.click(10, 0, 4);
    assert_eq!(test.at(10), Some(("dirt", 1)));
}

#[test]
fn creative_players_copy_full_stacks() {
    let mut test = Test::new(CHEST, &[(0, stack("stone", 3))]);
    test.click(0, 2, 3);
    assert_eq!(test.cursor(), None, "not in Survival");
    test.window.facts.creative = true;
    test.click(0, 2, 3);
    assert_eq!(
        (test.cursor(), test.at(0)),
        (Some(("stone", 64)), Some(("stone", 3)))
    );
}

#[test]
fn dragging_spreads_evenly_or_one_by_one() {
    let mut test = Test::new(CHEST, &[(1, stack("stone", 60))]);
    test.window.cursor = stack("stone", 20);
    test.click(OUTSIDE, 0, 5);
    for slot in 0..3 {
        test.click(slot, 1, 5);
    }
    test.click(OUTSIDE, 2, 5);
    assert_eq!(test.at(0), Some(("stone", 6)));
    assert_eq!(test.at(1), Some(("stone", 64)), "never more than a stack");
    assert_eq!(
        (test.at(2), test.cursor()),
        (Some(("stone", 6)), Some(("stone", 4)))
    );

    test.click(OUTSIDE, 4, 5);
    for slot in 4..10 {
        test.click(slot, 5, 5);
    }
    test.click(OUTSIDE, 6, 5);
    assert_eq!(
        (test.at(7), test.at(8)),
        (Some(("stone", 1)), None),
        "four items left"
    );
    assert_eq!(test.cursor(), None);
}

#[test]
fn a_drag_over_one_slot_is_a_click_and_another_click_ends_a_drag() {
    let mut test = Test::new(CHEST, &[(0, stack("dirt", 2))]);
    test.window.cursor = stack("stone", 8);
    test.click(OUTSIDE, 0, 5)
        .click(1, 1, 5)
        .click(OUTSIDE, 2, 5);
    assert_eq!((test.at(1), test.cursor()), (Some(("stone", 8)), None));
    test.click(1, 0, 0)
        .click(OUTSIDE, 0, 5)
        .click(2, 1, 5)
        .click(0, 0, 0);
    assert_eq!(
        (test.at(0), test.cursor()),
        (Some(("dirt", 2)), Some(("stone", 8)))
    );
    test.click(OUTSIDE, 2, 5);
    assert_eq!(test.at(2), None, "the drag is over");
}

#[test]
fn a_double_click_gathers_smaller_stacks_before_full_ones() {
    let slots = [
        (0, stack("stone", 64)),
        (5, stack("stone", 10)),
        (30, stack("stone", 20)),
        (31, stack("dirt", 3)),
    ];
    let mut test = Test::new(CHEST, &slots);
    test.window.cursor = stack("stone", 4);
    test.click(6, 0, 6);
    assert_eq!(test.cursor(), Some(("stone", 64)));
    assert_eq!((test.at(5), test.at(30)), (None, None));
    assert_eq!(
        (test.at(0), test.at(31)),
        (Some(("stone", 34)), Some(("dirt", 3)))
    );
}

#[test]
fn clicks_that_make_no_sense_change_nothing() {
    let slots = [(9, stack("stone", 5))];
    let mut test = Test::new(Layout::Player, &slots);
    for (slot, button, mode) in [
        (46, 0, 0),
        (-1, 0, 0),
        (i16::MIN, 0, 1),
        (9, 7, 0),
        (9, 9, 2),
        (9, -1, 2),
        (9, 3, 4),
        (9, 1, 5),
        (OUTSIDE, 2, 5),
        (OUTSIDE, 8, 5),
        (9, -128, 5),
        (9, 127, 5),
        (9, 0, 99),
    ] {
        test.click(slot, button, mode);
        assert_eq!((test.at(9), test.cursor()), (Some(("stone", 5)), None));
        assert!(test.window.thrown.is_empty());
    }
}

#[test]
fn crafting_table_shift_click_fills_grid_first_then_overflows_between_main_and_hotbar() {
    // Official 26.3: shift-clicking from main(10) fills the 3x3 grid(1..10) first.
    let mut test = Test::new(Layout::CraftingTable, &[(10, stack("stone", 10))]);
    test.click(10, 0, 1);
    assert_eq!((test.at(1), test.at(10)), (Some(("stone", 10)), None));

    // Shift-clicking from grid(1) goes forward into main(10).
    test.click(1, 0, 1);
    assert_eq!((test.at(1), test.at(10)), (None, Some(("stone", 10))));

    // Partial grid overflow: grid(1) has 60 stone, grid(2..9) full of dirt,
    // main(10) has 10 stone -> 4 merge into grid(1) and remaining 6 move to hotbar(37).
    let mut full_grid = vec![(1, stack("stone", 60)), (10, stack("stone", 10))];
    for g in 2..=9 {
        full_grid.push((g, stack("dirt", 1)));
    }
    let mut test = Test::new(Layout::CraftingTable, &full_grid);
    test.click(10, 0, 1);
    assert_eq!(test.at(1), Some(("stone", 64)));
    assert_eq!(test.at(10), None);
    assert_eq!(test.at(37), Some(("stone", 6)));

    // Shift-clicking hotbar(37) when grid is full moves into main(10).
    test.click(37, 0, 1);
    assert_eq!((test.at(37), test.at(10)), (None, Some(("stone", 6))));
}

#[test]
fn a_drag_begun_in_a_larger_window_does_not_end_in_a_smaller_one() {
    let worn = |_: &str| None;
    let window = |layout: Layout, cursor: Option<ItemStack>| Window {
        layout,
        slots: vec![None; layout.len()],
        hidden_off_hand: None,
        cursor,
        facts: Facts {
            worn: &worn,
            creative: false,
            reserved: &[],
            furnace: None,
        },
        thrown: Vec::new(),
    };
    let stone = ItemStack::try_new("minecraft:stone", 8, 64).ok();
    let mut drag = Drag::default();
    let mut chest = window(Layout::Chest(27), stone.clone());
    for (slot, button) in [(OUTSIDE, 0), (9, 1), (50, 1)] {
        chest.click(
            Click {
                slot,
                button,
                mode: 5,
            },
            &mut drag,
        );
    }
    // The end of the drag arrives for the player window, which has 46 slots.
    let mut player = window(Layout::Player, stone);
    player.click(
        Click {
            slot: OUTSIDE,
            button: 2,
            mode: 5,
        },
        &mut drag,
    );
    assert!(player.slots.iter().all(Option::is_none));
    assert_eq!(player.cursor.as_ref().map(ItemStack::count), Some(8));
}

#[test]
fn a_shift_click_into_a_furnace_goes_only_to_the_slot_the_item_belongs_in() {
    // Cases measured on the official 26.3 server (docs/PROVENANCE.md).
    const FIRST_HOTBAR: usize = 30;
    const FIRST_MAIN: usize = 3;
    let worn = |_: &str| None;
    let is_fuel = |item: &str| {
        matches!(
            item,
            "minecraft:coal" | "minecraft:stick" | "minecraft:oak_log"
        )
    };
    let can_smelt = |item: &str| matches!(item, "minecraft:oak_log" | "minecraft:beef");
    let shift = |item: &str, input: Option<ItemStack>, fuel: Option<ItemStack>| {
        let mut window = Window {
            layout: Layout::Furnace,
            slots: vec![None; Layout::Furnace.len()],
            hidden_off_hand: None,
            cursor: None,
            facts: Facts {
                worn: &worn,
                creative: false,
                reserved: &[],
                furnace: Some(FurnaceFacts {
                    is_fuel: &is_fuel,
                    can_smelt: &can_smelt,
                }),
            },
            thrown: Vec::new(),
        };
        window.slots[0] = input;
        window.slots[1] = fuel;
        window.slots[FIRST_HOTBAR] = stack(item, 1);
        let click = Click {
            slot: FIRST_HOTBAR as i16,
            button: 0,
            mode: 1,
        };
        window.click(click, &mut Drag::default());
        [0, 1, FIRST_MAIN, FIRST_HOTBAR]
            .map(|slot| describe(&window.slots[slot]).map(|(item, _)| item.to_owned()))
    };
    let name = |item: &str| Some(item.to_owned());
    // Smeltable and fuel: the input only, never the fuel slot.
    assert_eq!(
        shift("oak_log", None, None),
        [name("oak_log"), None, None, None]
    );
    assert_eq!(
        shift("oak_log", stack("beef", 1), None),
        [name("beef"), None, None, name("oak_log")]
    );
    // Smeltable with the input taken: stays put rather than going to storage.
    assert_eq!(
        shift("beef", stack("oak_log", 1), None),
        [name("oak_log"), None, None, name("beef")]
    );
    // Fuel with the fuel slot taken by another fuel: stays put.
    assert_eq!(
        shift("coal", None, stack("stick", 1)),
        [None, name("stick"), None, name("coal")]
    );
    // Neither: from the hotbar into storage.
    assert_eq!(shift("dirt", None, None), [None, None, name("dirt"), None]);
}

#[test]
fn nothing_goes_into_a_slot_with_an_unreadable_stack() {
    const RESERVED: usize = 1;
    let first_hotbar = 27 + 27;
    let mut test = Test::new(Layout::Chest(27), &[]);
    test.window.facts.reserved = &[RESERVED];
    let held = |window: &Window<'_>| describe(&window.cursor).map(|(_, count)| count);

    test.window.cursor = stack("dirt", 10);
    test.click(RESERVED as i16, 0, 0);
    assert_eq!(held(&test.window), Some(10), "left click");
    test.click(RESERVED as i16, 1, 0);
    assert_eq!(held(&test.window), Some(10), "right click");
    // A drag over three slots fills the other two.
    test.click(-999, 0, 5);
    for slot in 0..3 {
        test.click(slot, 1, 5);
    }
    test.click(-999, 2, 5);
    assert_eq!(held(&test.window), None);
    let counts =
        [0, 1, 2].map(|slot: usize| describe(&test.window.slots[slot]).map(|(_, count)| count));
    assert_eq!(counts, [Some(5), None, Some(5)], "drag");
    // A number key, then a shift-click, which goes on to the next free slot.
    test.window.slots[first_hotbar] = stack("stone", 3);
    test.click(RESERVED as i16, 0, 2);
    assert_eq!(test.window.slots[RESERVED], None, "number key");
    test.click(first_hotbar as i16, 0, 1);
    assert_eq!(test.window.slots[RESERVED], None, "shift-click");
    assert_eq!(test.window.slots[3], stack("stone", 3));
}
