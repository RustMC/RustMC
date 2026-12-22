# Fluids and falling blocks

Part of the [sources](../PROVENANCE.md) of RustMC.

## Scheduled block and fluid ticks (16 December 2026)

Measured on the official 26.3 server with `/tick freeze`, `/setblock`,
`/tick step` and `/save-all flush`, inspecting chunk `(0, 0)` NBT in
`dimensions/minecraft/overworld/region/r.0.0.mca`.

- Chunk NBT stores `block_ticks` and `fluid_ticks` as lists of compounds with
  fields `i` (string block or fluid id), `p` (int priority, `0` for normal),
  `t` (int relative delay in ticks from `LastUpdate`), and `x`, `y`, `z` (int
  world coordinates).
- Measured initial delays: `minecraft:water` (source and waterlogged blocks) 5,
  `minecraft:flowing_water` 5, `minecraft:lava` and `minecraft:flowing_lava`
  (Overworld) 30, `minecraft:sand` 2, `minecraft:red_sand` 2,
  `minecraft:gravel` 2, `minecraft:anvil` 2, `minecraft:dragon_egg` 5.
- Re-triggering a block already queued for the same `(pos, target)` leaves its
  remaining delay `t` unchanged (deduplicated keeping the earlier schedule).

## Water, lava and buckets (16 December 2026)

Measured on the official 26.3 server with `/tick freeze`, `/tick step`,
`/save-all flush` and bot clients, plus the official block tags
`minecraft:blocks_fluid_flow`, `minecraft:washed_away_by_fluids`,
`minecraft:blocks_motion` and `minecraft:air`.

- **Flow rules.** Water uses delay 5, horizontal drop-off 1 and slope-finding
  depth 4 (detects drop-offs up to 5 blocks from origin, spreads all 4 ways at
  6). Overworld lava uses delay 30, horizontal drop-off 2 and slope-finding
  depth 2 (detects drop-offs up to 3 blocks from origin, spreads all 4 ways at
  4). Default game rules on 26.3 are `water_source_conversion = true` and
  `lava_source_conversion = false`.
- **Mixing and world event.** Lava touching water horizontally or from above
  turns immediately (0 ticks) into `minecraft:obsidian` (source) or
  `minecraft:cobblestone` (flowing); lava flowing down into water turns the
  water block into `minecraft:stone` after 30 ticks. Each reaction sends
  `minecraft:level_event` (id 47) with event `1501` (`0x000005dd`), packed
  block position, data `0` and `disable_relative_volume = false` (17 bytes).
- **Waterlogging and blocking.** Waterlogged bottom slabs block downward flow;
  waterlogged top slabs and fences flow down; waterlogged straight stairs block
  down and their facing side; waterlogged closed bottom trapdoors block down.
  Blocks with a `waterlogged` property (including rails) stop flowing water.
  Blocks in `#minecraft:washed_away_by_fluids` and not in
  `#minecraft:blocks_fluid_flow` (without `waterlogged`) are replaced by fluid
  (water drops their loot, lava destroys them without loot).
- **Scene comparison.** 38 scenes covering flat ground, waterfalls, steps,
  holes at distances 1–6, walls, two sources, removed sources, waterlogged
  shapes, washed-away and blocking blocks, water+lava mixing in every
  arrangement, and chunk borders were stepped on the official 26.3 server and
  replayed on RustMC: 38/38 matched with 0 block differences across all
  intermediate and final checkpoints.
- **Vanilla terrain quietness and speed.** On 169 vanilla-generated chunks
  around spawn, 0 spontaneous block updates occurred on load; emptying water
  buckets around spawn produced 76 flow updates while `/version` reported
  20.0 TPS and 0.61 ms/tick (debug build).
- **Horizontal spread order and cross-fluid search (17 December 2026).**
  Inspecting `fluid_ticks` in `r.0.0.mca` after a 4-way water spread on
  official 26.3 established the horizontal spread order as north, south, west,
  east. Random multi-fluid scenes also confirmed that drop-off BFS passes
  through non-source cells of the opposite fluid.

## Falling blocks and combined random verification (17 December 2026)

Measured on the official 26.3 server with a spectator client inside simulation
distance, `/tick freeze`, `/setblock`, `/tick step` and `/save-all flush`.

- **Delays and landing ticks.** Sand, red sand, gravel, concrete powder and
  anvils wait 2 ticks before spawning `minecraft:falling_block` (`Add Entity`
  with `data = block_state_id`); dragon eggs wait 5 ticks. The entity spawns on
  the tick its scheduled block tick fires and takes its first physics step on
  that same tick (`vy -= 0.04; y += vy; collide; vy *= 0.98`), reproducing
  measured landing ticks for heights 1, 2, 3, 4, 5, 6, 8, 12 and 16 (sand:
  8, 11, 14, 16, 18, 19, 22, 28, 32; dragon egg h=1/4: 11/19; anvil h=2: 11).
- **Support, replacement and concrete powder.** A falling block starts falling
  when the block below is air, fluid, `#minecraft:fire` or
  `#minecraft:replaceable` (excluding 8-layer snow). On landing, replaceable
  cells except `snow[layers=2..=8]` are replaced; occupied partial/non-replaceable
  cells (`torch`, bottom slab, carpet, `snow[layers=2..=7]`) break the falling
  block into its own item (`gravel` drops gravel, not flint). Concrete powder
  hardens to `*_concrete` when placed next to water (horizontal or above), when
  water flows beside it, when entering a water block mid-fall, or on landing in
  or beside water; passing horizontally adjacent to water mid-fall does not
  harden it in mid-air.
- **Comparison.** 14 deterministic falling scenes (exact landing ticks, stacked
  columns, dragon egg, anvil, concrete powder, obstacles, replaceable blocks,
  mid-scene pillar break, chunk border) plus 200 random combined fluid +
  falling-block scenes (seed `202603`, checked at ticks 10, 25 and 45) were run
  on official 26.3 and replayed on RustMC: 214/214 scenes matched with 0 block
  differences (together with the 38 fluid scenes: 252/252 scenes, 0 differences).

## Where falling blocks come to rest (22 December 2026)

Measured on the official 26.3 server on a flat world: every one of the 35,723
block states was placed with `setblock ... strict`, a primed TNT (0.98 blocks
wide, as a falling block) was dropped into its cell, and its `Pos` was read
after 1,500 sprinted ticks. The heights are in
`server/game/falling/testdata/official_26_3_resting_heights.json`.

- Real falling dragon eggs on one state of each block and height (1,516) agreed
  on above, inside or through, apart from blocks that fell or broke themselves
  in the test. The one exception is `powder_snow`, which holds a falling block
  but not a TNT; the table has the falling block's result.
- `snow[layers=8]` is `14/16` high, not a full block, so a falling block breaks
  on it. Fences, walls and closed fence gates are `1.5` high.
- `nether_portal`, `end_portal` and `bubble_column` have nothing to rest on. They
  move the TNT and are listed as `0`; `potent_sulfur` throws it up and is listed
  as a full block.
- RustMC gives the same height for all 35,723 states:
  `RUSTMC_VANILLA_DATA=... cargo test -p rustmc-server --lib every_state_rests
  -- --ignored`.
- The 214 falling-block scenes and 38 fluid scenes of 17 December were recorded
  again and replayed with these heights: 252 of 252 match.
