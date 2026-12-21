# Light

Part of the [sources](../PROVENANCE.md) of RustMC.

## Directional light occlusion for slabs, stairs, and partial blocks (17 December 2026)

Measured directly on the official Java 26.3 server by building enclosed stone
chambers in chunk `(0, 0)` with sky light above or glowstone outside each of
the six cardinal faces and reading the resulting `level_chunk_with_light`
packets:

- **2x2 quadrant face-union rule.** Light stepping from block `A` to adjacent
  block `B` in direction `dir` is blocked iff the union of `A`'s outgoing face
  and `B`'s incoming face covers the full `1x1` square (`4/4` quadrants in
  shared world coordinates). Verified across single blocks and adjacent pairs
  (e.g., `bottom` slab beside `top` slab seals horizontally while two `bottom`
  slabs stay open; complementary stairs and `farmland`/`dirt_path` beside `top`
  slabs seal horizontally).
- **Snow layers** (corrected 19 December 2026). Every layer covers the full
  bottom face. Beside a `top` slab, layers `4..=7` seal the shared side and
  `1..=3` let light through; the first version of this note said all of them
  did. Two snow blocks side by side stay open. `snow[layers=8]` absorbs all
  light.
- **Comparison.** `814` sky and block light values in `77` cases: `53` single
  blocks (all 40 `oak_stairs` states, 5 `stone_slab` states including
  waterlogged, `snow[layers=1..=8]`) and `24` adjacent pairs, including
  `farmland`, `dirt_path` and every snow layer beside a `top` slab: **814 / 814
  matched (0 differences)**. The official values are in
  `worldgen/light/testdata/official_26_3_partial_light.json`, and the comparison
  runs with the normal tests.
- **Speed** (22 December 2026, i7-13650HX, one thread, release build). Lighting a
  chunk whose surroundings hold 16 full 48x48 rows of partial blocks takes
  0.57 ms; searching the neighbours in a list, as the first version did, took
  60.7 ms. `cargo test --release -p rustmc-server --lib shaped_rows_cost --
  --ignored --nocapture` repeats it.
