//! Inventory windows: what every click does to slots and cursor.
//!
//! Why: clients predict clicks, but the server decides. The same rules serve
//! every window, so one engine works on a list of slots with a layout that
//! says what each slot accepts and where shift-clicked items go.
//! Done: all seven click modes of the protocol (pick up and place, shift,
//! number keys and off-hand key, creative copy, drop keys, dragging, double
//! click), armor slots that hold one wearable item, take-only output slots,
//! and the curse of binding. Layouts: the player inventory and chests.
//! TODO: computing outputs (crafting fills its slot from outside).
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Click Container),
//! `Java Edition protocol/Inventory` (slot numbers), `Inventory` (controls).
//! Click sequences were compared with the official 26.3 server
//! (docs/PROVENANCE.md, inventory clicks).

use std::ops::Range;

use crate::item::ItemStack;
use crate::world::inventory::HOTBAR_SLOT_COUNT;

/// Slot number of a click outside the window.
pub const OUTSIDE: i16 = -999;
/// Button of mode 2 that swaps with the off hand.
pub const OFF_HAND_BUTTON: i8 = 40;
/// Storage slots of the player: main inventory, then hotbar.
pub const PLAYER_STORAGE: usize = 36;
const HOTBAR: usize = HOTBAR_SLOT_COUNT;
/// Input slots of the crafting table's 3x3 grid.
pub const TABLE_GRID_SLOTS: usize = 9;

/// Where an item can be worn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipmentSlot {
    Head,
    Chest,
    Legs,
    Feet,
    OffHand,
}

impl EquipmentSlot {
    /// The slot named `name` in the `minecraft:equippable` component.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "head" => Self::Head,
            "chest" => Self::Chest,
            "legs" => Self::Legs,
            "feet" => Self::Feet,
            "offhand" => Self::OffHand,
            _ => return None,
        })
    }
}

/// What a slot accepts when the player places items into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// Output only: items can be taken, not placed.
    Output,
    /// Furnace fuel slot: accepts fuel items and a single empty bucket.
    Fuel,
    /// Holds one item worn here.
    Armor(EquipmentSlot),
    Any,
}

/// The slots of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Output, 2x2 grid, armor, storage, off hand.
    Player,
    /// Output, 3x3 grid, then the player's storage.
    CraftingTable,
    /// Input (0), fuel (1), output (2), then the player's storage (3..39).
    Furnace,
    /// This many chest slots, then the player's storage.
    Chest(usize),
}

impl Layout {
    const OUTPUT: usize = 0;
    const GRID: Range<usize> = 1..5;
    const ARMOR: Range<usize> = 5..9;
    const MAIN: Range<usize> = 9..36;
    const PLAYER_HOTBAR: Range<usize> = 36..45;
    const OFF_HAND: usize = 45;
    const TABLE_GRID: Range<usize> = 1..1 + TABLE_GRID_SLOTS;
    const TABLE_MAIN: Range<usize> = 10..37;
    const TABLE_HOTBAR: Range<usize> = 37..46;
    const FURNACE_INPUT: usize = 0;
    const FURNACE_FUEL: usize = 1;
    const FURNACE_OUTPUT: usize = 2;
    const FURNACE_MAIN: Range<usize> = 3..30;
    const FURNACE_HOTBAR: Range<usize> = 30..39;

    /// Number of slots.
    pub const fn len(self) -> usize {
        match self {
            Self::Player => Self::OFF_HAND + 1,
            Self::CraftingTable => Self::TABLE_MAIN.start + PLAYER_STORAGE,
            Self::Furnace => Self::FURNACE_MAIN.start + PLAYER_STORAGE,
            Self::Chest(size) => size + PLAYER_STORAGE,
        }
    }

    /// Always `false`: every window shows the player's storage.
    pub const fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Where the player's storage starts: main inventory, then hotbar.
    pub const fn storage_start(self) -> usize {
        match self {
            Self::Player => Self::MAIN.start,
            Self::CraftingTable => Self::TABLE_MAIN.start,
            Self::Furnace => Self::FURNACE_MAIN.start,
            Self::Chest(size) => size,
        }
    }

    fn rule(self, slot: usize) -> Rule {
        match (self, slot) {
            (Self::Player | Self::CraftingTable, Self::OUTPUT) => Rule::Output,
            (Self::Furnace, Self::FURNACE_FUEL) => Rule::Fuel,
            (Self::Furnace, Self::FURNACE_OUTPUT) => Rule::Output,
            (Self::Player, 5) => Rule::Armor(EquipmentSlot::Head),
            (Self::Player, 6) => Rule::Armor(EquipmentSlot::Chest),
            (Self::Player, 7) => Rule::Armor(EquipmentSlot::Legs),
            (Self::Player, 8) => Rule::Armor(EquipmentSlot::Feet),
            _ => Rule::Any,
        }
    }

    /// The slot that shows the off hand, if this window has it.
    const fn off_hand(self) -> Option<usize> {
        match self {
            Self::Player => Some(Self::OFF_HAND),
            Self::CraftingTable | Self::Furnace | Self::Chest(_) => None,
        }
    }
}

/// One click, as Click Container describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Click {
    pub slot: i16,
    pub button: i8,
    pub mode: u32,
}

/// A drag in progress: the button that started it and the slots so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drag {
    kind: Option<DragKind>,
    slots: Vec<usize>,
}

impl Drag {
    /// Whether no drag is currently in progress.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.kind.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragKind {
    /// Left button: spread the cursor evenly.
    Even,
    /// Right button: one item per slot.
    Single,
    /// Middle button in creative: a full stack per slot.
    Full,
}

/// Furnace-specific item predicates used by [`Layout::Furnace`].
#[derive(Clone, Copy)]
pub struct FurnaceFacts<'a> {
    pub is_fuel: &'a dyn Fn(&str) -> bool,
    pub can_smelt: &'a dyn Fn(&str) -> bool,
}

/// What the rules need to know besides the slots.
pub struct Facts<'a> {
    /// Where an item is worn, if it is wearable.
    pub worn: &'a dyn Fn(&str) -> Option<EquipmentSlot>,
    pub creative: bool,
    /// Slots that look empty but hold a stack RustMC cannot read. Nothing
    /// can be put there.
    pub reserved: &'a [usize],
    /// Fuel and smelting predicates when `layout == Layout::Furnace`.
    pub furnace: Option<FurnaceFacts<'a>>,
}

/// The slots of an open window during one click. The off hand is part of it
/// even where the window does not show it, for the key that swaps with it.
pub struct Window<'a> {
    pub layout: Layout,
    pub slots: Vec<Option<ItemStack>>,
    pub hidden_off_hand: Option<ItemStack>,
    pub cursor: Option<ItemStack>,
    pub facts: Facts<'a>,
    /// Stacks thrown into the world by the click, in order.
    pub thrown: Vec<ItemStack>,
}

impl Window<'_> {
    /// Applies a click. Impossible ones change nothing, as on the official
    /// server, which answers them by sending its own state again.
    pub fn click(&mut self, click: Click, drag: &mut Drag) {
        const PICK_UP: u32 = 0;
        const SHIFT: u32 = 1;
        const SWAP: u32 = 2;
        const COPY: u32 = 3;
        const THROW: u32 = 4;
        const DRAG: u32 = 5;
        const COLLECT: u32 = 6;

        if click.mode == DRAG {
            self.drag(click, drag);
            return;
        }
        if drag.kind.is_some() {
            // Any other click ends a drag and is itself ignored.
            *drag = Drag::default();
            return;
        }
        let slot = usize::try_from(click.slot)
            .ok()
            .filter(|slot| *slot < self.slots.len());
        match (click.mode, click.button, slot) {
            (PICK_UP | SHIFT, 0 | 1, None) if click.slot == OUTSIDE => {
                self.throw_cursor(click.button == 1);
            }
            (PICK_UP, 0 | 1, Some(slot)) => self.pick_up_or_place(slot, click.button == 1),
            (SHIFT, 0 | 1, Some(slot)) => self.shift(slot),
            (SWAP, 0..=8, Some(slot)) => {
                let hotbar = self.layout.storage_start() + PLAYER_STORAGE - HOTBAR;
                self.swap(slot, Some(hotbar + click.button as usize));
            }
            (SWAP, OFF_HAND_BUTTON, Some(slot)) => self.swap(slot, self.layout.off_hand()),
            (COPY, _, Some(slot)) if self.facts.creative && self.cursor.is_none() => {
                self.cursor = self.slots[slot].as_ref().map(full);
            }
            (THROW, 0 | 1, Some(slot)) if self.cursor.is_none() => {
                self.throw_from(slot, click.button == 1);
            }
            (COLLECT, 0 | 1, Some(slot)) => self.collect(slot, click.button == 1),
            _ => {}
        }
    }

    fn accepts(&self, slot: usize, stack: &ItemStack) -> bool {
        if self.facts.reserved.contains(&slot) {
            return false;
        }
        match self.layout.rule(slot) {
            Rule::Output => false,
            Rule::Fuel => {
                stack.item() == "minecraft:bucket"
                    || self
                        .facts
                        .furnace
                        .is_some_and(|f| (f.is_fuel)(stack.item()))
            }
            Rule::Armor(place) => (self.facts.worn)(stack.item()) == Some(place),
            Rule::Any => true,
        }
    }

    /// Most items of `stack` this slot holds.
    fn limit(&self, slot: usize, stack: &ItemStack) -> u16 {
        match self.layout.rule(slot) {
            Rule::Armor(_) => 1,
            Rule::Fuel if stack.item() == "minecraft:bucket" => 1,
            Rule::Fuel | Rule::Output | Rule::Any => stack.max_stack(),
        }
    }

    /// Whether the player may take what is in the slot.
    fn can_take(&self, slot: usize) -> bool {
        let bound = matches!(self.layout.rule(slot), Rule::Armor(_))
            && self.slots[slot].as_ref().is_some_and(ItemStack::is_bound);
        self.facts.creative || !bound
    }

    fn throw_cursor(&mut self, single: bool) {
        let count = if single { 1 } else { u16::MAX };
        self.thrown.extend(take(&mut self.cursor, count));
    }

    fn throw_from(&mut self, slot: usize, whole: bool) {
        if self.can_take(slot) {
            let count = if whole { u16::MAX } else { 1 };
            self.thrown.extend(take(&mut self.slots[slot], count));
        }
    }

    fn pick_up_or_place(&mut self, slot: usize, single: bool) {
        let Some(cursor) = self.cursor.take() else {
            if self.can_take(slot) {
                let held = self.slots[slot].as_ref().map_or(0, ItemStack::count);
                // A right click takes the larger half.
                let count = if single { held.div_ceil(2) } else { held };
                self.cursor = take(&mut self.slots[slot], count);
            }
            return;
        };
        let accepted = self.accepts(slot, &cursor);
        let same = self.slots[slot]
            .as_ref()
            .is_none_or(|stack| stack.can_stack_with(&cursor));
        if accepted && same {
            let count = if single { 1 } else { cursor.count() };
            self.cursor = self.place(slot, cursor, count);
            return;
        }
        let held = self.slots[slot].as_ref().map_or(0, ItemStack::count);
        if held == 0 || !self.can_take(slot) {
            self.cursor = Some(cursor);
        } else if accepted && cursor.count() <= self.limit(slot, &cursor) {
            self.cursor = self.slots[slot].replace(cursor);
        } else if same && cursor.count() + held <= cursor.max_stack() {
            // An output joins the cursor only as a whole.
            let mut cursor = cursor;
            cursor.add(held);
            self.slots[slot] = None;
            self.cursor = Some(cursor);
        } else {
            self.cursor = Some(cursor);
        }
    }

    /// Puts up to `count` of `stack` into a slot that is empty or holds the
    /// same item, and returns the rest.
    fn place(&mut self, slot: usize, stack: ItemStack, count: u16) -> Option<ItemStack> {
        let held = self.slots[slot].as_ref().map_or(0, ItemStack::count);
        let room = self.limit(slot, &stack).saturating_sub(held);
        let count = count.min(room).min(stack.count());
        let mut rest = Some(stack);
        if let Some(placed) = take(&mut rest, count) {
            match &mut self.slots[slot] {
                Some(stack) => {
                    stack.add(placed.count());
                }
                empty => *empty = Some(placed),
            }
        }
        rest
    }

    /// Shift-click: moves the stack to another part of the window. What is
    /// left is moved again, so a stack of wearable items first fills the
    /// armor slot and the rest goes where other items go.
    fn shift(&mut self, slot: usize) {
        if !self.can_take(slot) {
            return;
        }
        while let Some(stack) = self.slots[slot].take() {
            let count = stack.count();
            let (target, backwards) = self.route(slot, &stack);
            let rest = self.fill(Some(stack), target, backwards);
            let left = rest.as_ref().map_or(0, ItemStack::count);
            self.slots[slot] = rest;
            if left == count {
                return;
            }
        }
    }

    /// Where a shift-clicked stack goes, and whether from the far end.
    fn route(&self, slot: usize, stack: &ItemStack) -> (Range<usize>, bool) {
        let storage = self.layout.storage_start()..self.layout.storage_start() + PLAYER_STORAGE;
        match self.layout {
            Layout::Chest(size) if slot < size => (storage, true),
            Layout::Chest(size) => (0..size, false),
            Layout::Furnace => {
                if slot == Layout::FURNACE_OUTPUT {
                    return (storage, true);
                }
                if slot == Layout::FURNACE_INPUT || slot == Layout::FURNACE_FUEL {
                    return (storage, false);
                }
                // Measured on the official 26.3 server: a stack this furnace
                // can smelt goes only to the input, else a fuel only to the
                // fuel slot; when that slot is full the stack stays put.
                if let Some(f) = self.facts.furnace {
                    if (f.can_smelt)(stack.item()) {
                        return (Layout::FURNACE_INPUT..Layout::FURNACE_INPUT + 1, false);
                    }
                    if (f.is_fuel)(stack.item()) {
                        return (Layout::FURNACE_FUEL..Layout::FURNACE_FUEL + 1, false);
                    }
                }
                if Layout::FURNACE_MAIN.contains(&slot) {
                    (Layout::FURNACE_HOTBAR, false)
                } else {
                    (Layout::FURNACE_MAIN, false)
                }
            }
            Layout::CraftingTable => {
                if slot == Layout::OUTPUT {
                    return (storage, true);
                }
                if Layout::TABLE_GRID.contains(&slot) {
                    return (storage, false);
                }
                // Official 26.3: shift-clicking from inventory fills the 3x3
                // grid first (merging or into empty cells), then falls back
                // between main inventory and hotbar.
                let grid_has_room = self.slots[Layout::TABLE_GRID]
                    .iter()
                    .any(|slot| match slot {
                        None => true,
                        Some(held) => held.can_stack_with(stack) && held.count() < held.max_stack(),
                    });
                if grid_has_room {
                    (Layout::TABLE_GRID, false)
                } else if Layout::TABLE_MAIN.contains(&slot) {
                    (Layout::TABLE_HOTBAR, false)
                } else {
                    (Layout::TABLE_MAIN, false)
                }
            }
            Layout::Player => {
                if slot == Layout::OUTPUT {
                    return (storage, true);
                }
                if Layout::GRID.contains(&slot) || Layout::ARMOR.contains(&slot) {
                    return (storage, false);
                }
                let place = (self.facts.worn)(stack.item());
                let worn = match place {
                    Some(EquipmentSlot::OffHand) => Some(Layout::OFF_HAND),
                    Some(place) => Some(Layout::ARMOR.start + place as usize),
                    None => None,
                };
                if let Some(worn) = worn
                    && worn != slot
                    && self.slots[worn].is_none()
                {
                    return (worn..worn + 1, false);
                }
                if Layout::MAIN.contains(&slot) {
                    (Layout::PLAYER_HOTBAR, false)
                } else if Layout::PLAYER_HOTBAR.contains(&slot) {
                    (Layout::MAIN, false)
                } else {
                    (storage, false)
                }
            }
        }
    }

    /// Tops up matching stacks in `range`, then uses empty slots.
    fn fill(
        &mut self,
        mut stack: Option<ItemStack>,
        range: Range<usize>,
        backwards: bool,
    ) -> Option<ItemStack> {
        let order = || {
            let (start, end) = (range.start, range.end);
            (start..end).map(move |slot| {
                if backwards {
                    end - 1 - (slot - start)
                } else {
                    slot
                }
            })
        };
        for empty in [false, true] {
            for slot in order() {
                let current = stack.take()?;
                let fits = match &self.slots[slot] {
                    Some(held) => !empty && held.can_stack_with(&current),
                    None => empty && self.accepts(slot, &current),
                };
                stack = if fits {
                    let count = current.count();
                    self.place(slot, current, count)
                } else {
                    Some(current)
                };
            }
        }
        stack
    }

    /// The slot or hidden off hand a key swaps with.
    fn other(&mut self, other: Option<usize>) -> &mut Option<ItemStack> {
        match other {
            Some(slot) => &mut self.slots[slot],
            None => &mut self.hidden_off_hand,
        }
    }

    /// A number key or the off-hand key: swaps a slot with that one.
    fn swap(&mut self, slot: usize, with: Option<usize>) {
        if with == Some(slot) || !self.can_take(slot) {
            return;
        }
        let Some(incoming) = self.other(with).take() else {
            let stack = self.slots[slot].take();
            *self.other(with) = stack;
            return;
        };
        if !self.accepts(slot, &incoming) {
            *self.other(with) = Some(incoming);
            return;
        }
        let limit = self.limit(slot, &incoming);
        let old = self.slots[slot].take();
        let mut rest = Some(incoming);
        self.slots[slot] = take(&mut rest, limit);
        if rest.is_none() {
            *self.other(with) = old;
            return;
        }
        // More than the slot holds: the rest stays, the old stack finds
        // another place or is thrown.
        *self.other(with) = rest;
        let start = self.layout.storage_start();
        let left = self.fill(old, start..start + PLAYER_STORAGE, false);
        self.thrown.extend(left);
    }

    /// Double click: gathers matching items onto the cursor, from stacks that
    /// are not full first.
    fn collect(&mut self, slot: usize, backwards: bool) {
        if self.slots[slot].is_some() && self.can_take(slot) {
            return;
        }
        let Some(mut cursor) = self.cursor.take() else {
            return;
        };
        let count = self.slots.len();
        for full_too in [false, true] {
            for index in 0..count {
                let slot = if backwards { count - 1 - index } else { index };
                let room = cursor.max_stack() - cursor.count();
                let gather = room > 0
                    && self.layout.rule(slot) != Rule::Output
                    && self.can_take(slot)
                    && self.slots[slot].as_ref().is_some_and(|stack| {
                        stack.can_stack_with(&cursor)
                            && (full_too || stack.count() < stack.max_stack())
                    });
                if gather && let Some(taken) = take(&mut self.slots[slot], room) {
                    cursor.add(taken.count());
                }
            }
        }
        self.cursor = Some(cursor);
    }

    fn drag(&mut self, click: Click, drag: &mut Drag) {
        const STAGES: i8 = 4;
        let kind = match click.button / STAGES {
            0 => DragKind::Even,
            1 => DragKind::Single,
            2 if self.facts.creative => DragKind::Full,
            _ => {
                *drag = Drag::default();
                return;
            }
        };
        let expected = drag.kind.is_none_or(|started| started == kind);
        match click.button % STAGES {
            0 if drag.kind.is_none() && self.cursor.is_some() => {
                drag.kind = Some(kind);
                drag.slots.clear();
            }
            1 if drag.kind.is_some() && expected => {
                let slot = usize::try_from(click.slot)
                    .ok()
                    .filter(|slot| *slot < self.slots.len() && !drag.slots.contains(slot));
                if let (Some(slot), Some(cursor)) = (slot, &self.cursor) {
                    let enough =
                        kind == DragKind::Full || usize::from(cursor.count()) > drag.slots.len();
                    if enough && self.can_drag_to(slot, cursor) {
                        drag.slots.push(slot);
                    }
                }
            }
            2 if drag.kind.is_some() && expected => {
                let slots = std::mem::take(drag).slots;
                self.finish_drag(kind, &slots);
            }
            _ => *drag = Drag::default(),
        }
    }

    fn can_drag_to(&self, slot: usize, cursor: &ItemStack) -> bool {
        self.accepts(slot, cursor)
            && self.slots[slot].as_ref().is_none_or(|stack| {
                stack.can_stack_with(cursor) && stack.count() <= stack.max_stack()
            })
    }

    fn finish_drag(&mut self, kind: DragKind, slots: &[usize]) {
        // The slots were checked against the window the drag began in.
        if slots.iter().any(|slot| *slot >= self.slots.len()) {
            return;
        }
        // A drag over one slot is a plain click on it.
        if let [slot] = slots
            && kind != DragKind::Full
        {
            self.pick_up_or_place(*slot, kind == DragKind::Single);
            return;
        }
        let Some(cursor) = self.cursor.take() else {
            return;
        };
        let share = match kind {
            DragKind::Even => cursor.count() / (slots.len().max(1) as u16),
            DragKind::Single => 1,
            DragKind::Full => cursor.max_stack(),
        };
        let mut left = Some(cursor);
        for slot in slots {
            let Some(cursor) = left.take() else {
                break;
            };
            if !self.can_drag_to(*slot, &cursor) {
                left = Some(cursor);
                continue;
            }
            left = if kind == DragKind::Full {
                self.place(*slot, full(&cursor), share);
                Some(cursor)
            } else {
                self.place(*slot, cursor, share)
            };
        }
        self.cursor = left;
    }
}

/// Takes up to `count` items out of a slot.
fn take(slot: &mut Option<ItemStack>, count: u16) -> Option<ItemStack> {
    let stack = slot.take()?;
    let count = count.min(stack.count());
    match stack.split(count) {
        Ok((taken, rest)) => {
            *slot = rest;
            Some(taken)
        }
        Err(stack) => {
            *slot = Some(stack);
            None
        }
    }
}

/// The same item as a full stack.
fn full(stack: &ItemStack) -> ItemStack {
    let mut stack = stack.clone();
    stack.add(stack.max_stack());
    stack
}
