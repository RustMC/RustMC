# Chests, barrels and furnaces

Part of the [sources](../PROVENANCE.md) of RustMC.

## Chests and barrels (17 December 2026)

Measured side-by-side against the official Java 26.3 server:

- **Screen opening, lids, and blocking.** Single chests and barrels send
  `minecraft:generic_9x3` (menu id 2) with `container.chest` /
  `container.barrel`; double chests (`type=right` slots `0..27` and `type=left`
  slots `27..54`, joined by CCW/CW facing offsets) send `minecraft:generic_9x6`
  (menu id 5) with `container.chestDouble`. Chests broadcast `Block Event`
  action 1 with the active viewer count (`1 -> 2 -> 1 -> 0`) and play
  `chest`/`copper_chest` open/close sounds; barrels toggle `open=true/false`.
  Blocks above chests were probed on official 26.3: `stone`, `soul_sand`,
  `mud`, and `oak_slab[type=double]` block the lid; `air`, `glass`,
  `oak_slab[type=top/bottom]`, `oak_stairs`, `chest`, `glowstone`, and leaves
  let it open.
- **Random click comparison.** 1,122 random clicks across 20 rounds (seed 202602):
  555 single-player clicks across chests and barrels (10 rounds) + 567
  two-player concurrent clicks on the same chest (10 rounds). After every
  non-drag click and after closing every round, all slots and cursors of both
  players matched official 26.3: 0 click differences and 0 close differences.
- **Cross-server world persistence and crash safety.** Loaded an official 26.3
  Anvil region (`dimensions/minecraft/overworld/region/r.0.0.mca`) containing a
  single chest with a `minecraft:custom_data` item, a north-facing double chest
  with items in both halves, and a barrel into RustMC; verified every readable
  slot, added an item to the single chest, saved, and reopened in official
  26.3: every item including the unread `custom_data` item survived untouched.
  Saved a fresh RustMC world after SIGKILL crash recovery through
  `containers.journal` and verified official 26.3 read all stored items.
  Breaking a chest drops all stored items as item entities.

## Furnaces, smokers, and blast furnaces (17 December 2026)

Measured side-by-side against the official Java 26.3 server:

- **Screen opening, properties, and NBT.** `minecraft:furnace` (menu 14,
  `container.furnace`), `minecraft:smoker` (menu 22, `container.smoker`), and
  `minecraft:blast_furnace` (menu 10, `container.blast_furnace`) open 39-slot
  windows (`0` input, `1` fuel, `2` output, `3..=38` player storage) and sync
  four `Set Container Data` properties (`0` `lit_time_remaining`, `1`
  `lit_total_time`, `2` `cooking_time_spent`, `3` `cooking_total_time`).
  Official 26.3 stores these as `Int` fields alongside `speed_multiplier`
  (`1.0f` for furnace, `2.0f` for smoker and blast furnace) and `RecipesUsed`.
- **Fuel burn durations** (superseded on 18 December: burn times now come
  from the data, see "Fuels and chest lids from the data" below; this hand-made
  table was wrong for 33 items). Measured `lit_total_time` on official 26.3 across
  100+ fuel items/families (every tier from 50 to 20,000 ticks, including
  `dried_kelp_block` = 4,001, `wooden_spear` = 200, `poplar_*`, `*_shelf` =
  300, `*_wool_slab` = 50, `leaf_litter` / dry grass = 100, and non-flammable
  nether wood exclusions) and verified integer floor halving in smokers and
  blast furnaces (`4001 -> 2000`, `67 -> 33`, `150 -> 75`, `50 -> 25`).
  Side-by-side live comparison of 33 fuel cases (27 furnace + 6 blast furnace,
  including `lava_bucket` -> `bucket` remainder): 0 differences.
- **Recipes, exact completion ticks, and persistence.** Loaded all 73 smelting,
  25 blasting, and 9 smoking recipes from official 26.3 data. Compared 20
  recipes (10 furnace, 5 smoker, 5 blast furnace) side-by-side against official
  26.3, including exact tick-of-completion verification (`2 sticks` +
  `cobblestone` = exact tick 200, `wet_sponge` + `lava_bucket` = exact tick 200
  producing `sponge` + `water_bucket`, `smoker` `potato` = exact tick 100,
  `blast_furnace` `raw_iron` = exact tick 100), fuel-runout cooldown (-2
  ticks/tick), and 16 furnaces smelting autonomously with nobody viewing:
  0 differences. Saved the RustMC world and verified official 26.3 loaded the
  furnace `block_entities` (`Items`, `lit_total_time`, `speed_multiplier`,
  `RecipesUsed`) cleanly.

## Fuels and chest lids from the data (18 December 2026)

- **Fuels.** Every fuel names its burn time and cooking speed in its item report
  (`minecraft:cooking_fuel`), as formulas in `context_int_provider` and
  `context_float_provider` that depend on `predicate/block/fast_cooking`.
  RustMC works them out for all three blocks. For all 347 fuel items the times
  equal those an independent script computed from the same files. An earlier
  version of this branch typed the fuels out and was wrong for 33 items: the
  mangrove propagule, cushions and wool stairs; the official server burns the
  propagule for 100 ticks, as the data says.
- **Chest lids.** Each of the 1,283 blocks was placed above a chest on the
  official server and the chest clicked: it stayed shut under 397 of them. The
  rule in `chests.rs` (full blocks without leaves, glass and a few named ones,
  plus mud and soul sand) gives the same answer for all 1,283.


### Chest sounds and recipe book ids (18 December 2026)

- Opening and closing each of the eleven chest kinds (chest, trapped chest,
  barrel and all eight copper chests, waxed or not) on the official 26.3
  server, with a test client listening for Sound packets: copper chests use
  `block.copper_chest.*` for the plain and exposed stages,
  `block.copper_chest_weathered.*` and `block.copper_chest_oxidized.*` for the
  later two, waxed or not. RustMC plays the same eleven pairs.
- Copper chests are recognised by the official `copper_chests` block tag.
- The recipe book's display, slot display and category ids are looked up by
  name in `reports/registries.json` instead of being written into the code.
- Shift-clicking into a furnace, smoker and blast furnace: 144 cases (12
  items with the input empty or taken, 6 with the fuel slot holding another
  fuel) on the official 26.3 server. A stack the furnace can smelt goes only
  to the input, otherwise a fuel goes only to the fuel slot, and when that
  slot is full the stack stays where it was; other items move between storage
  and the hotbar. RustMC matched in all 144 after the fix (it used to fall
  back to the fuel slot or to storage).
- Chest, barrel and copper chest open and close sounds were captured three
  times each on the official 26.3 server: volume 0.5 every time, pitch between
  0.90 and 1.00 (18 sounds), which is what RustMC sends.
- Buckets in furnaces, smokers and blast furnaces: 24 cases side by side.
  An empty bucket placed in the fuel slot by clicking stays there as a single
  bucket, but shift-clicking never sends one there; a water bucket is not
  fuel; a lava bucket burnt in a furnace leaves its bucket. RustMC matched all
  24.
