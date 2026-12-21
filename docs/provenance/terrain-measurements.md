# Terrain measured against saved worlds

Part of the [sources](../PROVENANCE.md) of RustMC.

## Vanilla oracle (T0, 30 September 2026)

The `vanilla_oracle` tool reads Anvil region files from single-player saves the owner's licensed client generated, so RustMC can measure its generator against vanilla ground truth. Nothing from any save is copied into the repository; the tool prints only derived column facts (height, block name, biome name) and aggregate match percentages. Format facts about 26.3 saves — heightmaps relative to the world minimum Y, mixed string/compound blockstate palettes, exact-width biome palettes stored as low as one bit — were established by parsing the owner's own world and are documented in `docs/research/`. Region decompression uses `flate2 1.1.5` (`MIT OR Apache-2.0`) with its locked transitive packages `crc32fast 1.5.2` (`MIT OR Apache-2.0`), `miniz_oxide 0.8.9` (`MIT OR Zlib OR Apache-2.0`), `adler2 2.0.1` (`0BSD OR MIT OR Apache-2.0`), and `simd-adler32 0.3.10` (`MIT`); each has an Apache-2.0-compatible option and was reviewed against the policy gate. `rustmc-tools` now depends on `rustmc-server` read-only to compare the live generator; this links no new third-party code. The NBT and region readers in `crates/rustmc-tools/src/nbt.rs` and `region.rs` were written from the public Anvil/NBT format descriptions and verified against the owner's save, not translated from any server implementation.

## Vanilla research review hardening (2 October 2026)

No new external generator source or game data was consulted for this change.
Review of the RustMC research implementation found that cyclic density
references and out-of-range gradient coordinates could crash a local oracle
run. Compilation now rejects reference cycles, deep reference chains, and
gradient ranges outside the supported 32-bit span; evaluation widens the
coordinate arithmetic before tiling. Biome interval documentation now matches
the inclusive implementation. Unsupported carver types retain their position
in a biome's carver list, preserving later seed indices, while malformed or
missing references fail with an error. Tests cover these cases with synthetic
data. The provisioned Overworld graph was checked locally; no private data is
committed. Volume wrappers, cache bounds, feature placement, and live chunk
integration remain open before any client-visible parity claim.

## Java 26.3 motion heightmap review (2 October 2026)

The owner-local Java 26.3 server jar was inspected with `javap` in `/tmp` to
check the predicates for `MOTION_BLOCKING` and `MOTION_BLOCKING_NO_LEAVES`.
Both capture a block when its matching heightmap tag applies **or** its fluid
state is nonempty. RustMC's independent chunk adapter had omitted fluid states
from both motion heightmaps; the classification and synthetic round-trip tests
now include them. No game code, class file, or asset was added to the repository.
The adapter still uses a coarse state classification for the block tags and
needs per-state validation against versioned data before claiming exact
heightmap parity.

## Interpolated density cache (2 October 2026)

This optimization consulted no new game source or third-party implementation.
Linux `perf` on RustMC's own release binary attributed the largest CPU share
to repeated Perlin sampling while evaluating interpolated density nodes. The
node now memoizes its eight corner values by aligned world cell in a bounded
cache. It retains the existing volume evaluation and interpolation arithmetic;
eviction recomputes the same immutable values. The published seed-2026 save
comparison counts remained identical after the change. Timing and limits are
recorded in the M3 Overworld milestone note.

## Second-seed save observation (2 October 2026)

The read-only `inspect_vanilla_save` tool parses the owner's local Java 26.3
`level.dat` and `data/minecraft/world_gen_settings.dat` as compressed NBT.
Their observed metadata supplies version, seed, Overworld generator/settings,
modded flag, enabled packs, and spawn coordinates without printing player
records. The source is an owner-generated save; it remains untracked. A second
default-preset seed was compared through the existing oracle, and its
denominators and residuals are recorded in the M3 Overworld milestone note.
No competing server source was used for this observation.

## Vertical biome save comparison (7 October 2026)

The `vanilla_oracle biome_volume` reader decodes each stored section's 64
biome palette cells with the existing tested NBT and packed-palette reader.
Each cell is scored at its 4×4×4 bottom block coordinate against the
independent generator's 3D climate placement. The owner-generated Java 26.3
seed-2026 save supplied 81 generated chunks over `-4..4` in X and Z; the
aggregate result and residual counts are in the M3 Overworld milestone note.
No save content or bulk placement table is checked in. A self-authored
two-biome section fixture checks quart Y, negative chunk origins, and palette
decoding; the comparison was then run against the local save.

## Unmodeled placement-modifier gap report (11 October 2026)

`vanilla::feature` now counts placement modifiers it recognizes but does not
model in `unimplemented_features`, keyed `placement:<kind>`, once per
placed-feature document carrying the kind — the same per-document shape the
configured-type counter already used, so the map stays a statement of what the
pack asks for rather than what this generator does. The kinds and their counts
come from the operator-provisioned data pack's own `worldgen/placed_feature`
JSON, walked with `python3` in the same session that ran the loader, and from
this repository's `parse_placement_modifier`; no Mojang or Paper source,
binary, or decompiled class was read or needed. Over the provisioned pack's
273 placed features, 419 of 1,170 modifier occurrences use one of 10 kinds this
generator does not model, and the report grows from 46 to 56 keys. The 10 new
keys' per-document counts are 148, 111, 91, 26, 12, 8, 6, 4, 3, 1 — 410
increments from 419 occurrences, because 7 documents repeat
`minecraft:block_predicate_filter` and `twisting_vines.json` repeats
`minecraft:offset` three times, suppressing 9 repeats. Counting per document
rather than per occurrence is what makes the key a statement about placed
features instead of about chains.
Nothing about the placement itself changed: no draw count, no position and no
written block moves, and the report's pre-existing keys came out identical.
The evidence is a whole-column comparison rather than a sampled one: the
generator's `column_ids` path, run at both commits over seed-2026 1×1 and 2×2
chunk squares and a seed-2027 1×1 square (43,580, 169,660 and 32,243 columns),
wrote byte-equal block content and identical occupancy and growth aggregates.
Two limits are stated rather than implied. First, this ledger has no
production consumer yet — the server does not print it at startup; the ignored
`smoke_prints_the_pack_wide_gap_report` is what surfaces it, and the counts are
asserted by unit tests, so the gap report is currently a verified diagnostic
rather than an operator-visible surface. Second, the `placement:` and `target:`
prefixes are a naming convention, not a namespace check. Configured-type and
`placement:` counts track documents rather than registry entries; `target:`
counts track unsupported rule occurrences, including nested rules.

## Oracle measurement attestation and denominators (11 October 2026)

Two measurement failures on one day produced plausible numbers instead of
errors, so the oracle now refuses to answer a question it cannot actually
answer. A save directory was passed as the seed-2026 reference while it was a
different world (seed `1792166558050215585`, bzip2-compressed chunks), and a
second run compared against a still-populating save and reported 71.49% over
2,040 of 2,401 columns as if it were the committed 98.61% baseline. Neither was
flagged: the tool never read `level.dat`, and its denominators are save-driven,
so a missing chunk shrinks the denominator instead of failing the run.

`rustmc_tools::save` is now the single reader of a save's own version and world
seed — `level.dat` plus `data/minecraft/world_gen_settings.dat`, the same
storage layout `inspect_vanilla_save` already validated against the owner's
26.3 saves — and every mode that takes a `<seed>` (`worksheet`, `compare`,
`substance`, `block_compare`, `biome_volume`, `census_compare`, `column`)
attests that argument against the stored value before measuring, exits non-zero
naming both seeds and the path when they differ, and treats unreadable metadata
as an error rather than a skipped check. `inspect` deliberately stays
unattested: it is the tool you reach for when attestation fails. Every scoring
mode then prints one machine-readable denominator line,
`coverage scored=N expected=M missing=K unaccounted=U source=S`, and exits
non-zero unless the run is complete — where `scored` and `expected` count the
columns or chunks the mode asked the save for, not the positions inside them.
`--allow-partial` downgrades only the exit status, for exploratory runs on a
save that is still generating; it does not rescue a run that scored nothing.
Measured on the seed-2026 save: `block_compare <save> 2026 60000 60003 8 <root>`
asks for a square the save does not hold, prints
`coverage scored=0 expected=1 missing=1 unaccounted=0 source=vanilla` and exits
1 with `nothing was scored` whether or not the flag is present, while the same
command over `0 … 15 … 8` prints `coverage scored=4 expected=4 missing=0` and
exits 0. Letting the empty case pass under `--allow-partial` was this guard's own
first defect, found by running it rather than by reading it; a unit test now
pins both halves. (The `preview` and `experimental` terrain tokens of that time
were removed with their generators in December 2026.)

The denominator line goes to standard error, not standard output: the 3D
`substance` report is pinned in this file by md5 and the M3 `block_compare`
grids line-for-line, so a measurement-integrity change must not become a change
to the published measurement. Verified against the pre-change binary, built from
`e8ee4d0` whose tree is identical to the merged main this branch carries,
standard output is byte-identical and the exit statuses match for these exact
commands on the seed-2026 save: `census <save> 0 15`;
`column <save> 2026 0 0 vanilla <root>` (183 lines);
`substance <save> 2026 0 0 1 vanilla <root>`; and
`block_compare <save> 2026 0 15 8 <root>`. The argument slots are load-bearing
for the claim itself: an earlier run put the data root in `column`'s terrain slot,
so both binaries failed identically and the "byte-identical stdout" it recorded
was two empty files proving nothing. Against a mismatched seed argument,
`substance <save> 2027 0 0 1 vanilla <root>` used to emit a 37-line report and
exit 0; it now prints nothing and exits 1 naming both seeds.

A real partial square shows the middle case: `block_compare <save> 2026 0 4080
255 <root>` reaches past what the owner's save holds and reports
`coverage scored=35 expected=289 missing=254 unaccounted=0 source=vanilla`
(`missing_chunks=247`, `ungenerated_columns=7`), exiting 1 without the flag and 0
with it, printing the same coverage line either way.

What attestation does *not* cover, stated so it is not assumed: it compares the
stored world seed, and it pins the game version rather than reporting it — the
shared reader refuses any save whose stored `Version.Name` is not `26.3`, the
rule `inspect_vanilla_save` already applied — but it does not compare the
dimension or the active data packs: the seed-2027 save reports
`was_modded=true` with `fabric-convention-tags-v2` enabled, so a matching seed
still requires the operator to know which packs generated the terrain. The bzip2
(compression type 4) region limitation is unchanged: this repository's reader
decodes zlib and uncompressed chunks only, and now says so rather than silently
reporting fewer columns. On the wrong-world run, the seed attestation now fires
first and names the stored seed `1792166558050215585`, while the seedless
`census` mode on the same directory still exits 1 with
`unsupported chunk compression type 4 in (0, 0)` — so a mismatched save is
identified before the codec reaches a chunk, and a bzip2 save is still refused
loudly in its own right. A third layout fact is recorded here because it wasted
an operator-looking check during this slice: these 26.3 single-player saves hold
the overworld chunks under
`dimensions/minecraft/overworld/region/` — 27 region files there in the seed-2026
save — and there is no top-level `region/` directory at all, so a "the save has no
chunks" conclusion drawn from `ls <save>/region` is a path error, not an empty
world. The count is easy to over-report: `find <save> -name '*.mca'` returns 175
files for that save, but only 107 of them are region directories (27 under
`overworld/region`, 50 under `the_end/region`, 30 under `the_nether/region`) and
the other 68 are sibling `entities/` and `poi/` stores, so 27 is the number of
region files whose chunks this oracle can compare. That split was re-counted here
because an earlier draft of this paragraph published the 175 as overworld region
files. No Mojang or third-party server code was read for this change; the
attested fields and this layout are structure observed in the owner's own saves.

Independent review of this branch then found a hole in the guard's own coverage:
`biome_volume` returned `no generated chunks found in the sampled range` from its
empty-square path *before* printing any denominator, so a seeded scoring mode
could still exit 1 with a zero-byte standard output and no denominator at all —
the exact shape the guard exists to close. Measured on the seed-2026 save,
`biome_volume <save> 2026 60000 60003 <root>` asks for a chunk square the save
does not hold and printed nothing before the change; it now prints
`coverage scored=0 expected=16 missing=16 unaccounted=0 source=vanilla` on
standard error and exits 1 naming the empty measurement, identically with
`--allow-partial`, while `biome_volume <save> 2026 0 3 <root>` still exits 0 with
656 bytes of report and `coverage scored=16 expected=16 missing=0`. The ordering
is not a regression this branch introduced: the same early return was reproduced
against the pre-change binary, so it is recorded here as a gap the guard left
open rather than as a behaviour change against main.

A further synthetic-region check found that a stored chunk root with an empty
`sections` list was counted as a complete chunk by `biome_volume`, `census`,
`census_compare`, and `census_names`, despite supplying no biome cells or block
states. The readers now count that placeholder as missing, so a one-chunk
square reports `coverage scored=0 expected=1 missing=1 unaccounted=0` and
exits non-zero with or without `--allow-partial`. The regression constructs
its own minimal uncompressed Anvil region and asserts that both the family
census and name histogram score zero chunks; no owner save is copied into the
test. Populated chunks continue through the same decoders and report layout.
The same review then supplied a malformed nonempty section with a block-state
palette but no `Y` coordinate: the family census previously skipped it and
counted its chunk as complete. The census now refuses `section without Y`
instead of silently omitting those blocks; a synthetic test pins the error.

Two hardenings came out of the same review. `rustmc_tools::nbt` bounded every
read by the size of the input but not the recursion: a crafted stream of list and
compound headers descends once per six bytes and overflows the stack long before
it runs out of input, so `payload`, `compound` and `anonymous` now carry a depth
and refuse anything past `MAX_DEPTH = 64` levels with
`NBT nesting exceeds 64 levels` instead of crashing the tool. That ceiling is
reasoned, not measured — 26.3 chunk and `level.dat` storage nests a handful of
levels, and the new tests pin that a 62-deep list chain parses while the next
level is refused. Under the bound the release binary re-ran, on the owner's own
saves: `substance <save> 2026 -384 384 16 vanilla <root>` (2,401 columns, 40
lines, the pinned md5 unchanged), `census <save> 0 63` (16 chunks, exit 0),
`inspect <save> 0 0` (both metadata files, exit 0) and
`compare <save> 2027 -384 384 16 vanilla <root>` (exit 0, `scored=2401
expected=2401`). Those cover every chunk of both published squares plus the save
metadata, so the bound rejects no real data here; it does not re-verify the
`column`, `block_compare 0 15 8` or the hour-long seed-2027 `block_compare`
recipes recorded above, which all read through the same `parse_root` path and
passed on the previous head. `SEED_MODES` was a list
with nothing behind it: two tests in the binary now read the tool's own usage
block, require the modes that document a `<seed>` to be exactly the attested
modes, and require every mode the usage error offers to have a dispatch arm, so a
future seed-taking mode cannot be documented and left unattested.

### 14 October 2026: block-tag reference decoding for 26.3 data

The operator-provisioned official Java 26.3 pack contains 300 block-tag JSON
files and 278 string entries beginning with `#`; an independent read-only JSON
inventory found that all 278 targets exist in that pack. The public data shape
is a literal block identifier such as `minecraft:stone` or a reference such as
`#minecraft:blocks_motion`. RustMC's tag loader previously inserted the latter
as if it were a block name. This change resolves string and object `id` tag
references transitively, stops cycles with a per-tag visited set, rejects a
missing required reference, and skips a missing optional reference. It keeps
support for the loader's earlier object `tag` form. Synthetic tests cover
literals, nesting, cycles, optional and required missing references, and the
case where an optional duplicate must not hide a required missing reference.
The ignored operator-pack test is opt-in through `RUSTMC_VANILLA_DATA` and
checks that `blocks_motion_in_heightmap` contains stone and oak leaves, while
its no-leaves counterpart contains stone but not oak leaves; neither contains
short grass. The local pack itself, owner saves, and generated data are not
committed. No third-party server implementation was consulted for this change.

A fresh detached release build of merged main `7fdfa4b` and a separate release
build of the candidate each ran `vanilla_oracle census_compare <save> 2026 0 31
vanilla <data-root>` on the same owner save. Both scored 4/4 stored chunks and
1,024 generated columns, with byte-identical standard output and coverage on
standard error; this sample shows no ore or vegetation census change on main.
One sequential process run each took 9.10 s wall / 9.05 s user before and
8.75 s wall / 8.70 s user after. Those single measurements are diagnostic
run times, not evidence of a speed improvement or a bound for other squares.
The tag loader is bounded by the provisioned pack's tag graph but does not
validate literal block IDs against the runtime registry. Ground-cover and
heightmap semantics in the separate draft PR are not measured by this mainline
A/B and require their own final-tip oracle and client checks.

### 14 October 2026: vegetation census families and a false log match

This is a measurement correction, not new vegetation generation. The block
names come from the owner's Java 26.3 saved block-state histogram and the
operator-provisioned 26.3 game data; a separate name-level grouping of the
save's `census_names` output checked the class totals without using
`census_family`. No save or game-data file is tracked. The `flowers` row name
is retained with corrected small-flower membership; the old definition also
included `pitcher_plant` and used `with_rose` instead of `wither_rose`. Its
historical 2,401-chunk sample has no exact square recorded here, so its 1,598
count is a legacy
measurement, not a value under the corrected definition. Neither number is a
count of all flowers. New `wildflowers`, `bushes` (bush and
firefly bush) and `tall_flowers` rows count stored block rows, so both halves
of a tall plant count where present. `pitcher_plant` is in the tall group, and
the misspelled `with_rose` match was corrected to `wither_rose`. Generic
`*_stem` was too broad for logs: only the crimson and warped wood stems,
including stripped variants, now join `*_log` and `*hyphae` there; crop,
mushroom and big-dripleaf stems no longer do.

On the seed-2026 save's `0..255` square, both old and new release census tools
scored **256/256 chunks**. Logs move **6,837 → 6,653**, exactly the 184
`big_dripleaf_stem` rows in the name histogram. Existing `grasses=2,622` and
`flowers=34` are unchanged. New rows are `wildflowers=1,453`,
`bushes=39` (33 bush + 6 firefly bush), and `tall_flowers=112` (80 rose bush
+ 32 lilac). On `-128..127`, **256/256 chunks** were stored: logs remain
6,795, grasses 2,543, selected small flowers 95, and the new rows are
wildflowers 1,008, bushes 101, tall flowers 112. The name histogram agrees
for those new families too. For `0..255`, removing only the corrected log
line and added family lines leaves all 26 other report lines and the
`coverage scored=256 expected=256 missing=0` line byte-identical. One
sequential release run per build took 0.15 s wall / 0.14 s user on merged
main `5c23390` and 0.17 s wall / 0.16 s user on this candidate. These very
short single runs do not show a speed change. The separate ground-cover draft
has not been used to claim vegetation parity from these save-only numbers,
and a four-family census is
still only a selected slice of 26.3 vegetation.

## Simple Overworld ground vegetation (19 November 2026)

Data-driven placement in [`feature.rs`](../../crates/rustmc-server/src/vanilla/feature.rs), [`plant_support.rs`](../../crates/rustmc-server/src/vanilla/plant_support.rs), and [`generator.rs`](../../crates/rustmc-server/src/vanilla/generator.rs) now runs simple non-tree ground vegetation and aquatic/column vegetation whose semantics are settled by the 26.3 data pack, public `minecraft.wiki` articles, and save measurement, without claiming vanilla vegetation parity:

- **Placement modifiers and int providers:** All six vanilla heightmap kinds (`WORLD_SURFACE_WG`, `WORLD_SURFACE`, `OCEAN_FLOOR_WG`, `OCEAN_FLOOR`, `MOTION_BLOCKING`, `MOTION_BLOCKING_NO_LEAVES`), `minecraft:offset` (horizontal reach bounded to `MAX_PATCH_REACH = 16` across the 3×3 chunk replay window), `minecraft:random_chance`, 26.1 `"min"`/`"max"`/`"plateau"` fields on `trapezoid`/`uniform`, plateaued `trapezoid`, `biased_to_bottom`, `clamped`, and `weighted_list`.
- **Predicates, state providers, and configured features:** `minecraft:replaceable` (`#minecraft:replaceable`), `minecraft:would_survive` (for `#supports_vegetation` single-row and double plants, `#supports_dry_vegetation`, sugar cane adjacent water/frosted ice, cactus ground and orthogonal air clearance, cactus flower, and aquatic plants; saplings stay gated), `minecraft:rotated` block state providers, named `worldgen/block_state_provider/*.json` resolution, `minecraft:block_column` (`prioritize_tip` true/false trimming), `minecraft:random_selector`, `minecraft:weighted_random_selector`, and `minecraft:random_boolean_selector`.
- **Performance and halo safety:** Added O(1) `BlockTags` membership indexing, single-row halo solid rule evaluation (`Air`/`Fluid` bypass without 384-row `base_column_ids`), allocation-free `has_biome` checks, and conservative horizontal write-bounds pruning for unreachable neighbor anchors outside active RNG loops or on zero-draw subtrees.
- **Public `minecraft.wiki` revisions cited in code:** `Placed feature` (`3816343`), `Heightmap` (`3806795`), `Configured feature` (`3840399`), `Configured feature/int provider` (`3267224`), `Block predicate` (`3840614`), `Block state provider` (`3828513`), `Block properties/Solid (legacy)` (`3717400`), `Biome definition (Java Edition)` (`3862553`), `Random Selector` (`3818741`), `Random Boolean Selector` (`3818739`), `Cave Vines (feature)` (`3818484`), `Flower` (`3887970`), `Tall Grass` (`3899862`), `Bush` (`3899792`), `Firefly Bush` (`3871336`), `Sugar Cane` (`3899892`), `Cactus` (`3902732`), `Cactus Flower` (`3868794`), `Dead Bush` (`3870644`), `Red Shrub` (`3903902`), `Seagrass` (`3901734`), `Kelp` (`3894359`), `Brown Mushroom` (`3887431`), `Waterlogging`, `Java Edition 26.1` (`3880954`), and `Java Edition 26.2` (`3880953`).

### Documented square census (`0..31`, seed `2026`) and speed check

Running release `vanilla_oracle census_compare <save> 2026 0 31 vanilla <data-root>` (and `census_names <save> 0 31 60`) scored `4/4` saved chunks and `1,024` generated columns (`missing=0 unaccounted=0`):

- **Terrain and ore parity preserved (byte-identical before → after):** `stone` (`81,836` save / `79,795` rustmc), `deepslate` (`41,698` / `55,056`), `coal_ore` (`1,040` / `1,037`), `deepslate_coal_ore` (`6` / `9`), `iron_ore` (`236` / `216`), `deepslate_iron_ore` (`51` / `96`), `copper_ore` (`404` / `409`), `deepslate_copper_ore` (`18` / `54`), `gold_ore` (`19` / `13`), `deepslate_gold_ore` (`55` / `86`), `redstone_ore` (`8` / `2`), `deepslate_redstone_ore` (`97` / `120`), `lapis_ore` (`30` / `30`), `deepslate_lapis_ore` (`37` / `64`), `diamond_ore` (`0` / `2`), `deepslate_diamond_ore` (`75` / `101`), `granite` (`4,182` / `4,192`), `diorite` (`4,489` / `4,173`), `andesite` (`4,290` / `4,231`), and `tuff` (`3,452` / `4,112`).
- **Simple vegetation before → after:** `grasses` moved **`0 → 38`** (save `21`, band `96:38` vs `96:21`) and `bushes` moved **`0 → 13`** (save `1`, band `96:13` vs `96:1`). `logs` (`0` vs save `100`) and `leaves` (`0` vs save `973`) stayed zero because trees are out of scope. Because oak/birch trees and forest leaf litter (at least `373` blocks summed across the top-60 `census_names` entries) are not yet placed, `MOTION_BLOCKING` and `WORLD_SURFACE_WG` snap to exposed `grass_block` instead of tree canopies, leaving more unshaded ground for `patch_grass_forest` and `patch_bush`.
- **Single-thread chunk benchmark (`bench_vanilla_chunks`):** `--side 4 --mode columns` moved from `1444.7 ms` (`90.29 ms/chunk`, pass 2 `37.9 ms`) before to `1474.8 ms` (`92.18 ms/chunk`, `+2.1%`, pass 2 `24.8 ms`) after; `--side 1 --origin-x 500 --origin-z 500 --mode columns` moved from `611.4 ms` (`611.40 ms/chunk`, pass 2 `1.1 ms`) before to `549.8 ms` (`549.77 ms/chunk`, `-10.1%`, pass 2 `1.2 ms`) after.
- **Remaining residuals:** On the `0..31` square's `VEGETAL_DECORATION` step (`deep_dark`, `dripstone_caves`, `forest`), 7 of 15 placed features now model (`forest_flowers`, `patch_bush`, `flower_default`, `patch_grass_forest`, `patch_pumpkin`, `patch_sugar_cane`, `patch_firefly_bush_near_water`). Out-of-scope entries (`trees_birch_and_oak_leaf_litter`, `trees_plains`, `glow_lichen` / `multiface_growth`, huge mushrooms/fungi, structures) and entries whose exact PRNG/noise/light rules are unsettled by public wiki sources (`noise_threshold_count`, `noise_based_count`, `noise_threshold`, `noise`, `dual_noise`, `count_on_every_layer`, `vegetation_patch`, `waterlogged_vegetation_patch`, `block_pile`, `sequence`, `has_sturdy_face`, `solid`, `brown_mushroom`/`red_mushroom` light checks, `leaf_litter`, and unresolved `block_state_provider` references) remain typed and gated in diagnostics.
