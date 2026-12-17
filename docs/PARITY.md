# Vanilla parity

How closely each RustMC feature behaves like vanilla Java Edition 26.3, and the
evidence. "Matches" is used only with a measured match rate; a feature without
a recorded comparison is "not started", whatever code exists.

Comparisons use the official 26.3 data reports and data-generator output, and
observations of real vanilla worlds; the methods and full numbers are in
[PROVENANCE.md](PROVENANCE.md) and [BENCHMARKS.md](BENCHMARKS.md).

| Feature | Status | Evidence | Known differences |
| --- | --- | --- | --- |
| Overworld terrain shape (opt-in vanilla generator) | partial | One seed-2026 vanilla save, 2,401 sampled columns: exact surface height 96.00%, biome 99.92%, top block 95.44%; 3D substance 98.61% of 347,483 sampled positions (PROVENANCE.md sessions 5 to 13) | One seed and one preset measured; structures are not generated |
| Ores and stone blobs (opt-in vanilla generator) | partial | Aggregate per-family block counts against the same save (PROVENANCE.md sessions 10 to 13) | Measured as counts per family, not position by position |
| Ground vegetation (opt-in vanilla generator) | partial | Per-family counts against the same save (PROVENANCE.md, simple Overworld ground vegetation) | Trees are not placed, so ground plants exceed vanilla counts where trees would stand |
| Overworld of the playable server (`terrain = "vanilla"`) | partial | Finished chunks against two worlds made by the official 26.3 server with structures off, 324 chunks each: seed 2026 98.505% of 11,513,855 blocks equal, seed 12345 97.952% of 10,903,944; biomes 99.996% and 100% of 55,296 sampled cells ([PROVENANCE.md](PROVENANCE.md), chunk engine) | No structures, desert wells or fossils; no block entities (chest loot, spawners); some trees, moss and clay patches stand elsewhere; sculk veins too frequent; poplar shape estimated |
| Light of the playable server's vanilla terrain | partial | Sky and block light spread over 3x3 chunks, checked against an exhaustive reference in unit tests; seen in the 26.3 client | Slabs and stairs let light through; not compared with the official server's light values |
| Default terrain of the playable server | not applicable | Original coordinate-derived terrain, not a vanilla imitation | Intentionally different from vanilla |
| Items and data components | not started | Item stacks and the slot codec exist; no comparison recorded | |
| Crafting, smelting, brewing | partial | Pure crafting matcher (`recipes`) compared against official 26.3 across all 1,242 data-driven crafting recipes (1,242 / 1,242 matched, 0 differences); 2x2 grid clicks (1,870 clicks, 0 differences); 3x3 crafting table clicks (1,833 clicks across 30 rounds + 30 close returns, 0 differences); recipe book `Place Recipe` (18 cases in 3x3 and 2x2, 0 differences; 1,202 crafting recipes in `Recipe Book Add`); furnaces, smokers and blast furnaces compared against official 26.3 across 33 fuel burn-time cases (every tier 50..20,000 + blast furnace floor halving), 20 recipes across all 3 workstations (including exact tick-of-completion 200/200 & 100/100, `lava_bucket` -> `bucket`, `wet_sponge` + `bucket` -> `water_bucket`, and autonomous smelting while closed), and RustMC -> official 26.3 Anvil `block_entities` persistence: 0 differences ([PROVENANCE.md](PROVENANCE.md)) | On disconnect, RustMC returns crafting grid and cursor items to player inventory instead of dropping them as item entities; all crafting recipes are sent unlocked on join; furnace smelting experience (`RecipesUsed` is stored in NBT, not awarded yet), furnace recipe book tab, banner duplicate, shield decoration, map extending, decorated pot, stonecutting, smithing, and brewing are not implemented yet |
| Food, health, damage | not started | | |
| Tools and block drops | not started | | |
| Enchantments | not started | | |
| Loot tables | partial | Blocks mined in Survival drop what the official tables give; chests, mobs and fishing are not covered | |
| Mob and animal AI, spawning | not started | Removed in Phase 0 ([code review](history/code-review.md)) | |
| Fluids | not started | Removed in Phase 0 ([code review](history/code-review.md)) | |
| Redstone | not started | | |
| Block breaking and placing | partial | Packets checked against the official 26.3 packet report; reach 4.5 (Creative 5.0) per minecraft.wiki `Attribute`; end-to-end test with two clients | Default block state placed (no stair facing etc.); no dig times or tool rules; replaceable blocks such as grass are not replaced; RustMC adds a 1.0-block reach allowance |
| Switchable blocks (doors, trapdoors, fence gates, levers, buttons) | matches | 610 cases compared side-by-side with the official 26.3 server (all 22 doors, 22 trapdoors, 13 fence gates, 12 lever faces/facings, 15 buttons, sneak bypass, sounds and button timing): 0 differed ([PROVENANCE.md](PROVENANCE.md)) | No redstone signal propagation, no arrow activation of wooden buttons, and no hand-swing broadcast |
| Chests and barrels | matches | 1,122 random clicks compared side-by-side against official 26.3 (555 single-player across chest & barrel + 567 two-player concurrent on a shared chest): 0 click diffs, 0 close diffs; lid Block Events (1->2->1->0), blocked-lid checks (`stone`, `soul_sand`, `mud`, double slabs vs `glass`, single slabs), double chests (`type=left`/`right`), break drops, SIGKILL crash survival (`containers.journal`), and round-trip Anvil `block_entities` world interop with official 26.3 including unread `kept` items ([PROVENANCE.md](PROVENANCE.md)) | Trapped chest redstone output, loot tables rolled on first open, ender chests, and custom container titles are not implemented yet |
| Player movement | partial | Packet layouts from minecraft.wiki `Java Edition protocol/Packets` (protocol 777) | No collision with blocks; a RustMC limit of 10 blocks per packet is applied instead of vanilla's movement checks |
| Seeing other players | partial | Player Info Update/Remove, Spawn Entity, Entity Position Sync and Set Head Rotation ids checked against the packet report; end-to-end test | No entity metadata (skin layers, poses), no swing animations, latency always 0 |
| Saved worlds | partial | Chunk NBT read from a real 26.3 save; restart end-to-end test; round-trip chest and barrel `block_entities` (including double chests and unread `kept` items) verified against official 26.3 | Only the Overworld; entities, non-container block entities and vanilla day time are not read or written |
| Commands | not started | Parsing only; see [COMMANDS.md](COMMANDS.md) | |
| Commands on the playable server | partial | Syntax and permission levels from the minecraft.wiki command pages; end-to-end test | Eleven commands; no command tree, so no client suggestions; no selector arguments; `give` does not drop what does not fit; reply wording is modelled on vanilla's, not compared |
| Chat | partial | Packet layouts from minecraft.wiki (protocol 777); end-to-end test | Relayed as unsigned system chat; no chat type formatting |
