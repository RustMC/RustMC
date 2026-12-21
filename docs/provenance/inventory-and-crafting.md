# Inventory and crafting

Part of the [sources](../PROVENANCE.md) of RustMC.

## Inventory clicks and thrown items (16 December 2026)

Measured on the official 26.3 server with bots, as a black box.

- **Clicks.** Two servers, the official one and RustMC, got the same random
  inventory and the same random clicks: left, right, shift, number keys, the
  off-hand key, the drop keys, double clicks and drags, on every slot but the
  crafting ones. All 46 slots and the cursor were compared after each click. 30
  rounds with 1,837 clicks showed no difference. Two earlier runs had found that
  shift-clicking a stack of wearable items wears one and moves the rest, and that
  a creative menu item above its stack size is not stored.
- **Thrown items** (52 throws) start 0.3 below the eyes with 0.3 blocks per tick
  along the view and 0.1 upwards. The upward part varies by up to 0.1 (standard
  deviation 0.041), the sideways part by up to 0.02.
- **Block drops** (60) start within 0.25 of the middle of the block on each axis,
  lowered by half the item's height, with 0.2 upwards and up to 0.1 to each
  side.
- **Velocities** in Spawn Entity use the compact vector described in
  `protocol/entity_spawn/velocity.rs`.
- **Item entity metadata and creative drops.** Dropping a diamond sword with
  Sharpness V, custom name `"Blade"`, and damage 12 sent `set_entity_data` with
  index 8, type 7 (`Slot`), the full component-carrying `Slot` payload, and
  `0xFF`. Sending `set_creative_mode_slot` with slot `-1` in Creative throws
  the stack (40-tick pickup delay, empty and over-stacked items ignored,
  ignored in Survival) subject to a per-player spam throttle: each accepted
  drop adds 20 to a counter that decays by 1 per tick and permits a drop while
  `counter + 20 < 1500` (measured: bursts of 100, 200, and 300 in one tick each
  spawn 74 items without disconnecting; waiting 1 tick permits 1 more, then
  steady-state 1 every 20 ticks; waiting 23, 43, and 103 ticks permits 2, 3,
  and 6 drops; normal `Q`-drops do not affect this counter).

## Crafting recipes (16 December 2026)

All 1,763 official 26.3 recipe files under `data/minecraft/recipe/` were loaded
by `recipes::Recipes::load` (1,247 active crafting recipes; 19 unmodeled special
recipes — 16 banner duplicate, shield decoration, map extending, and decorated
pot — skipped; 497 non-crafting workstation recipes skipped).

- **Live recipe comparison.** All 1,242 data-driven crafting recipes (827
  shaped, 375 shapeless including all 17 suspicious stews with status effects,
  33 transmute including 32 bundle/shulker dyes and map cloning, 6 leather/wolf
  armor dyes, and 1 tipped arrow imbue) were placed in a live crafting table on
  the official 26.3 server and compared slot-0 item ID, count, and components
  against `Recipes::craft_3x3`: **1,242 / 1,242 matched (0 differences)**.
- **Special recipes and remainders.** Measured live on official 26.3:
  - Tool repair: `new_damage = max_damage - (rem1 + rem2 + floor(max_damage * 0.05))`
    (verified on iron pickaxes 200+200 -> 138 and diamond swords 1000+1000 ->
    361); preserves only `#minecraft:curse` enchantments and strips other
    enchantments and `custom_name`.
  - Leather armor and firework star dye RGB tables: all 16 dyes measured
    individually for both `minecraft:dyed_color` and `minecraft:firework_explosion`
    (the two tables differ), plus multi-dye and re-dye blending (`red + blue ->
    0x00AD5398`).
  - Firework stars, star fade, and firework rockets: wire formats verified for
    `minecraft:firework_explosion` (ID 70) and `minecraft:fireworks` (ID 71);
    1-gunpowder rockets without stars omit the component patch because
    `{flight_duration: 1}` is the item default.
  - Written book cloning: generation `0 -> 1`, `1 -> 2`, `2 -> rejected`;
    original book stays behind in the grid; `minecraft:written_book_content`
    (ID 57) wire format verified.
  - Map cloning (`crafting_transmute`): 1 `filled_map[map_id=7]` + 2 `map` ->
    3 `filled_map[map_id=7]` with no remainder; `minecraft:map_id` (ID 48) wire
    format verified.
  - Remainders: `cake` leaves 3 `bucket`, `honey_block` leaves 4 `glass_bottle`,
    `sugar_from_honey_bottle` leaves 1 `glass_bottle`, `tipped_arrow` leaves no
    remainder for `lingering_potion`.
  - Transmute rejects same-color dyeing (`black_bundle + black_dye -> empty`).

## Items held at death (16 December 2026)

Measured with a bot on the official 26.3 server: a player with 5 sand in the
hotbar, 10 stone in the 2x2 grid and 7 dirt on the cursor was killed. After the
respawn three item entities lay within 50 blocks, and two with
`keep_inventory` on, when the sand stayed with the player. The grid and the
cursor therefore always drop. The client was sent only the sand at the moment
of death; the other two appeared by the respawn. RustMC drops all of them at
the moment of death.

## Clicks in the 2x2 crafting grid (16 December 2026)

A script sent the same random clicks to the official 26.3 server and to RustMC:
30 rounds with a grid filled from nine pairs of ingredients, a random inventory
and 60 clicks, a third of them on the result. After every click both servers
sent the whole window. All 47 slots were equal after each of 1,870 clicks
(seed 7). Creative players may also put items straight into the grid.

## Crafting table window and recipe book (17 December 2026)

Measured side-by-side against the official Java 26.3 server:

- **Screen opening and slot layout.** Right-clicking `minecraft:crafting_table`
  sends `Open Screen` with `minecraft:crafting` (menu id 12) and title
  `{"translate":"container.crafting"}`, followed by `Set Container Content`
  with 46 slots (`0` output, `1..=9` 3x3 grid, `10..=36` main inventory,
  `37..=45` hotbar) plus cursor, with no sound or block event.
- **Shift-click routing.** Shift-clicking from player storage (`10..=45`) moves
  into the 3x3 crafting grid (`1..=9`) first, overflowing any remainder between
  main inventory (`10..=36`) and hotbar (`37..=45`); shift-clicking from the
  grid moves forward into storage (`10..=45`); shift-clicking output (`0`)
  crafts repeatedly backwards into storage (`45..=10`).
- **Return priority and lifecycle.** Closing the window returns cursor first,
  then grid slots `1..=9`, topping up the active hotbar slot first, then the
  off-hand slot (if non-empty and stackable), then matching stacks in `0..36`,
  then empty slots in `0..36` (overflow is thrown). Walking past
  `interaction_range + 4.0` (8.5 blocks in Survival, 9.0 in Creative) or
  breaking the table sends `Close Container` and returns items identically.
  On player disconnect, official 26.3 drops cursor and grid items as item
  entities; RustMC returns them to player inventory before saving so items are
  not lost.
- **Random click comparison.** 1,833 random clicks across 30 rounds (seed 202601)
  covering all 7 click modes, 3x3 recipes and remainder recipes, plus closing
  the window after every round: 0 click differences and 0 close-return
  differences.
- **Recipe book.** Captured `Recipe Book Add`, `Place Recipe` and `Place Ghost
  Recipe` wire formats on official 26.3 (`SlotDisplay::Tag` uses a 26.3
  `HolderSet<Item>`, `SlotDisplay::ItemStack` encodes `item_id`, `count`,
  `0`, `0`). Shaped recipes placed via `Place Recipe` center with integer
  offsets `((gh - rh) / 2, (gw - rw) / 2)`; repeating a click adds +1 craft;
  shift-clicking places the maximum crafts; missing ingredients clear the grid
  and send `Place Ghost Recipe`. Compared 18 `Place Recipe` cases across 3x3
  and 2x2 windows plus wire decoding of all 1,202 crafting recipes in
  `Recipe Book Add`: 0 differences.
