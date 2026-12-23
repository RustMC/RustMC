# Benchmark methodology

M0 has no server-performance results. Later startup reporting must separate `process_started`, `listeners_bound`, `protocol_ready`, `world_ready`, first playable join, first chunk, and dirty/crash recovery. A bound socket is not playable readiness. Compare any generated Boot Image with simple loading, including generation and corruption behavior.

Capacity workloads must include spread-out players, clustered players, movement-heavy sessions, and entity/simulation-heavy worlds. Record hardware, OS, toolchain, build profile, configuration, world seed/data, client mix, warm/cold state, sample count, raw timings, and error/overload behavior. Report latency distribution only with adequate samples; do not infer high percentiles from a handful of trials. Measure tick critical path, barrier wait, queue depth, disk backpressure, first join/chunk latency, and correctness. Replay and partition-independence failures reject an optimization even if throughput improves. Idle bot connections do not prove playable capacity.

## M1 local startup observations (29 September 2026)

These are **development-listener bind timings, not Minecraft server startup or first playable join**. The release binary was built from commit `7df14d7ed9ba161092002815cd8b15e0c212d7fa` with Rust 1.98.1 on Linux 7.0.12-201.fc44.x86_64, x86_64, 13th Gen Intel Core i7-13650HX (20 logical CPUs). Configuration: `config/rustmc.example.toml`, loopback port 0, no clients or world. Build time is separate: Cargo reported 0.44 s for an incremental release rebuild after the last code change; an earlier first release build after M1 code changes took 3.43 s. Neither is a clean-build benchmark.

Historical method: the M1 measurement script requested `POSIX_FADV_DONTNEED` for the executable before each `cold_hint` launch, then immediately ran a `warm_repeat` launch. The kernel may retain cached pages, so `cold_hint` is **not a verified cold OS-cache condition**. `code_entry_to_bound_ms` is the monotonic interval from the beginning of Rust `main` to successful local bind, reported by the process. `parent_spawn_to_bound_ms` was measured by the parent process from just before process creation until its `listener_bound` line was read; it includes process creation, scheduling, and pipe delivery. Each child received SIGTERM and exited cleanly. No high-percentile or capacity claim follows from these ten samples. The historical script was retired when developer tools moved to Rust; do not treat the new method as a reproduction of its cache hint.

The tool that took these samples measured the removed preview listener and is gone. A new one has to time the real server, up to its `Done (` line.

| Cycle | Mode | Cache-drop requested | Code entry to bind (ms) | Parent spawn to bound (ms) |
| --- | --- | --- | ---: | ---: |
| 1 | cold_hint | yes | 0.100 | 0.715 |
| 1 | warm_repeat | no | 0.115 | 0.727 |
| 2 | cold_hint | yes | 0.083 | 0.594 |
| 2 | warm_repeat | no | 0.092 | 0.638 |
| 3 | cold_hint | yes | 0.088 | 1.532 |
| 3 | warm_repeat | no | 0.086 | 0.702 |
| 4 | cold_hint | yes | 0.097 | 4.136 |
| 4 | warm_repeat | no | 0.080 | 0.865 |
| 5 | cold_hint | yes | 0.079 | 4.369 |
| 5 | warm_repeat | no | 0.100 | 0.786 |

The large difference in parent-observed times reflects process/page-cache and host noise, not game readiness. Future measurements must add actual protocol and world readiness, client join, first chunk, dirty recovery, and representative workloads before any server-performance claim.

## Original terrain prototype observations (29 September 2026)

*Historical: this generator was removed in December 2026.*

These numbers measure **generation only** for the independent `Generator` prototype; no Minecraft chunk encoding, network delivery, lighting, client rendering, or disk I/O exists in this path. On the same Fedora host and Rust 1.98.1 toolchain described above, `cargo build --release -p rustmc-server --example measure_generation --locked` reported 0.12 s for the final incremental example rebuild (an earlier build reported 0.44 s). Those build durations are separate from the measurements. Then `target/release/examples/measure_generation 2026 25` generated 25 adjacent 16×16×128 chunks in process order from coordinates (-5,-5) through (-1,-3), with seed 2026. Each number is the monotonic interval around one call to `Generator::generate`, including its block allocation; `black_box` keeps the complete result observable to the optimizer. No cache control, repetitions, or load isolation was attempted; these are raw development observations, not a throughput or latency claim.

| Chunk coordinate order | Generation time (microseconds) |
| --- | --- |
| (-5,-5) through (4,-5) | 46, 24, 25, 24, 24, 24, 23, 23, 24, 23 |
| (-5,-4) through (4,-4) | 22, 23, 23, 22, 21, 22, 21, 21, 22, 23 |
| (-5,-3) through (-1,-3) | 21, 22, 23, 23, 23 |

**Encoding and delivery were unavailable for this prototype measurement.** Later preview observations are recorded below.

## Java 26.3 local Creative preview observations (29 September 2026)

*Historical: the terrain preview measured here was removed in December 2026.*

A real Java 26.3 client joined the opt-in loopback preview with seed 2026 and
server view radius 32. The development build was used; the client was also
rendering and other desktop work was running. RustMC logged separate monotonic
intervals for the first ten generated chunks. `generation_us` spans the pure
terrain call; `encoding_us` spans protocol encoding; `queue_and_write_us`
starts after encoding and ends when bytes are handed to the local TCP socket.
Socket write completion is **not** client receipt, rendering, or a network
latency measurement. There was no cache control or repetition, so these are
raw diagnostic samples, not a startup, throughput, speed, or capacity claim.

| Stage (microseconds, first ten chunks) | Raw observations |
| --- | --- |
| Generation | 1218, 1005, 1194, 1198, 772, 1228, 700, 756, 763, 705 |
| Encoding | 9821, 12849, 12713, 10884, 8311, 9663, 7961, 8069, 8100, 9126 |
| Queue plus socket write | 84, 106, 116, 88, 96, 93, 73, 79, 81, 100 |

The user and agent visually observed chunks and several biome surfaces, but no
client timestamp or first-render interval was captured. The current encoder
sends direct vertical skylight and has no full light propagation. A proper
performance study must use a release build, repeated runs, controlled client
movement, profiling, and end-to-end delivery timestamps before comparison.

## Data-driven Overworld generation speed (19 November 2026)

The September client recording above used the original preview terrain,
which generates a chunk in about a millisecond. The opt-in data-driven
Overworld generator was far slower: in a real Java 26.3 session with eight
generation workers the server logged a median of 6.7 s (maximum 15 s) of
`generation_us` per chunk, so a radius-32 view could not fill in play.

Method: release build of `bench_vanilla_chunks`, seed 2026, the default 4x4
chunk square at origin, one pass with a freshly constructed generator (cold
caches), single thread, operator-provisioned 26.3 data root. The machine is a
shared 20-thread desktop; each before/after pair was run back to back, so the
numbers are diagnostic, not a capacity claim. A CPU profile (`perf`) of the
full-chunk mode guided each change.

| Mode (ms per chunk) | Before | After |
| --- | --- | --- |
| `columns` (full chunk) | 2,795 | 509 |
| `substance` | 822 | 162 |
| `heights` | 381 | 72 |

What changed:

- `minecraft:cache` density nodes now memoise values per column when the
  wrapped function provably does not depend on `y` (zero-`y_scale` noise,
  y-slices, the horizontal shift noises, `find_top_surface`, and expressions
  built only from those). Before, the climate and terrain-shaping trees were
  re-evaluated for every block of a column. The memo key keeps the sign of
  `y`, because a zero-`y_scale` noise multiplies `y` by `0.0`, which is `-0.0`
  below zero.
- Biome selection searches a bounding-box tree over the 7,594-row
  multi-noise table instead of scanning every row. Subtrees are skipped only
  when their distance lower bound proves no row inside can beat the current
  best `(fitness, row)`, so ties still resolve to the earlier table row.
- One libm `floor` call per smeared noise sample became an exact
  truncate-and-correct conversion.

Output is unchanged: 81 chunk packets around spawn (radius 4) produced by
the new build are byte-identical to the previous build's cached packets; a
unit test and an ignored data-root test compare the tree search with the
full scan on 5,000 synthetic and 50,000 random targets against the vanilla
table; all ignored data-root tests pass. Still open: the remaining time is
spread between Perlin sampling (about half) and biome search (about a
third); end-to-end client delivery timings are not yet recorded.

### Per-chunk density volume fill and local hot caches

Method: same single-threaded release measurement as above (seed 2026, cold
first pass on a freshly constructed generator, 4×4 chunk square at origin plus
one isolated chunk at `(500, 500)`).

| Mode (ms per chunk) | Before | After per-chunk density fill | After climate fill + local aquifer cache |
| --- | ---: | ---: | ---: |
| `columns` (4×4) | 528.06 | 260.96 | 221.55 |
| `substance` (4×4) | 178.52 | 26.24 | 17.15 |
| `heights` (4×4) | 73.68 | 17.72 | 12.20 |
| `columns` isolated `(500, 500)` | 3,233.18 | 1,027.94 | 901.95 |

What changed:

- `VanillaGenerator` now fills `final_density` once per chunk (`16 × height × 16`)
  via `Density::sample_volume` into a bounded 16-chunk (two-generation, 32-entry
  / 12 MiB cap) cache, and all per-chunk column readers (`base_column_ids`,
  `surface`, `top_block`, `substance`, `terrain_top`, `terrain_top_exhaustive`)
  index into that array instead of calling `Density::sample` block-by-block.
- `Density::sample_volume` also dispatches `Unary`, `Clamp`, `BlendDensity`,
  `RangeChoice`, and `y`-independent leaves, and `fill_interpolated_cell`
  evaluates in `lerp3` order so volume-filled `final_density` values are
  bit-identical to point samples.
- `chunk_biomes` fills the six climate densities over a chunk's `4 × (height/4) × 4`
  quart grid via `sample_volume` and populates the quart biome cache column by
  column (`y` innermost).
- `NoiseBasedAquifer` keeps a single-chunk flat `3 × 48 × 3` cell-center and
  fluid-status array plus cached skip bound so per-block queries avoid repeated
  hash lookups while keeping the cross-chunk `BoundedCache` stores intact.

Evidence: 81/81 chunk packets around spawn (radius 4) are byte-identical to
the baseline build, oracle `substance` and `census_compare` outputs against the
seed-2026 save are byte-identical, and all 63 ignored data-root tests pass
(including bit-identical volume-vs-point `final_density` and climate-target
checks over four chunks). In a CPU profile of `columns`, the remaining time is
dominated by `BiomePlacement::search` (58.51 %), `PerlinNoise` sampling (17.06 %
across `sample_and_lerp`, `get_smeared`, and `get`), and `Density::sample`
(5.52 %); a flat compiled density program was skipped because `Density::sample`
dispatch is below 10 %.

### Column-coherent biome search

Method: same single-threaded release measurement as above (seed 2026, cold
first pass on a freshly constructed generator, 4×4 chunk square at origin plus
one isolated chunk at `(500, 500)`, operator-provisioned 26.3 data root),
comparing the pre-change baseline against the updated build.

| Mode (ms per chunk) | Before | After |
| --- | ---: | ---: |
| `columns` (4×4) | 241.27 | 169.78 |
| `substance` (4×4) | 15.65 | 16.13 |
| `heights` (4×4) | 10.64 | 12.15 |
| `columns` isolated `(500, 500)` | 862.87 | 714.36 |

What changed:

- `BiomePlacement::find_column` groups each quart column in
  `VanillaGenerator::chunk_biomes` into runs whose five non-depth quantized
  targets (`temperature`, `humidity`, `continentalness`, `erosion`, `weirdness`)
  are equal (`fixed_run_len`), computes each row's fixed-part fitness `A_i`
  once per run, partitions the `COLUMN_SCAN_FALLBACK_ROWS = 1024` smallest
  `(A_i, row)` pairs with `select_nth_unstable_by` (tuned across
  `128..2048` by measurement), and sorts only that prefix by `(A_i, row)`
  ascending so ties keep the earlier table row.
- Each `BiomePlacement` precomputes the sorted, merged, disjoint union of all
  rows' `depth` intervals (`depth_ranges`) so `min_depth_fitness` yields the
  exact lower bound `D(t4) = min_i distance_depth(t4)^2` in `O(log |depth_ranges|)`
  (0 inside any interval). The column scan stops as soon as
  `A_i + D(t4) > best_fitness` (or `A_i + D(t4) == best_fitness` with
  `row > best_row`), avoiding full-table scans at negative depth targets when
  all placement rows have `depth.min >= 0`.
- When a cell has not terminated after examining `COLUMN_SCAN_FALLBACK_ROWS`
  rows and the `(K + 1)`-th row's bound does not prove termination,
  `find_column` stops the scan and resolves that cell through the bounding-box
  tree (`find_row_with_seed`, seeded with the better of the scanned prefix
  winner and `last_winner`), updating `last_winner` across both paths to keep
  the vertical warm start tight.
- Reusable scratch buffers (`ColumnSearchScratch` inside `ClimateScratch`)
  keep the 7,594-row order buffer across runs and chunks without per-run or
  per-cell allocations, while `BiomePlacement::find` retains the bounding-box
  tree for out-of-grid point lookups (`biome(x, z, y)` misses, point queries,
  and tests).

Evidence: 289/289 chunk packets around spawn (radius 8) are byte-identical to
the baseline build, oracle `census_compare` and `biome_volume` outputs against
the seed-2026 save are byte-identical, all 975 workspace tests pass (with 64
ignored), and all 64 ignored data-root tests pass in release mode (including
exact `find_column == find == brute force` checks across all 12,288 quart
cells of 8 chunks, 3,000 random synthetic runs with deliberate ties and
mid-column splits, 2,000 negative-depth runs above non-negative depth
intervals, a fallback-limit test verifying winners beyond
`COLUMN_SCAN_FALLBACK_ROWS`, and a quantized overflow-bound check asserting
`|A_i| + max_depth_term <= 7.27e12` against `i64::MAX`, with an observed
maximum of `1,516,900,650` across the 8 chunks). Compared with the baseline,
`columns` (4×4) improves by 29.6 % (`241.27` to `169.78 ms/chunk`) and
`columns` isolated `(500, 500)` improves by 17.2 % (`862.87` to
`714.36 ms/chunk`). In a CPU profile of `columns` (2×2 square),
`BiomePlacement::search` (cache-miss `biome` lookups plus tree fallbacks
beyond 1,024 rows) accounts for 28.58 %, `PerlinNoise` sampling accounts for
26.09 % (`15.86 %` `sample_and_lerp`, `8.37 %` `get_smeared`, `1.86 %` `get`),
`Density::sample` accounts for 7.49 %, `NoiseBasedAquifer::substance` accounts
for 4.89 %, `BiomePlacement::find_column` accounts for 4.04 %,
`FeatureData::run_chain` accounts for 3.84 %, `partition_at_index` plus
`small_sort_general` accounts for 3.58 % (`2.29 %` + `1.29 %`),
`sample_interpolated_block_step` accounts for 2.68 %, and
`Density::sample_volume` accounts for 2.42 %.

### Shared cross-worker chunk products (19 November 2026)

Throughput method: release build of `bench_vanilla_chunks --mode throughput --workers 16 --radius 8`, seed 2026, `minecraft:overworld`, operator-provisioned 26.3 data root and chunk registry table. Sixteen worker threads—each owning a `VanillaGenerator` and `RegistryTables` compiled before the timer starts—pull chunk positions from one shared queue in the server's chunk order (`ordered_view`) around `(0, 0)` with direction `(0, 0)` over the radius-8 square (`17 × 17 = 289` chunks) and run `chunk_from_generator` plus `encode_chunk` cold with no packet cache. Single-thread `columns` mode (`--repeat 1`) was also measured back to back at `(500, 500)` (`1 × 1`) and `(0, 0)` (`4 × 4`).

| Workload | Before | After | Speedup |
| --- | ---: | ---: | ---: |
| `throughput` (16 workers, radius 8, chunks/s) | 27.52 | 115.44 | 4.20× |
| `throughput` elapsed time (289 chunks, ms) | 10,503.0 | 2,503.4 | 4.20× |
| `throughput` per-chunk `p50` (ms) | 569.6 | 126.7 | 4.50× |
| `throughput` per-chunk `p95` (ms) | 815.0 | 208.2 | 3.91× |
| `throughput` per-chunk `max` (ms) | 942.6 | 377.1 | 2.50× |
| `columns` isolated `(500, 500)` (ms/chunk) | 746.10 | 651.94 | 1.14× |
| `columns` `4 × 4` at `(0, 0)` (ms/chunk) | 170.06 | 100.54 | 1.69× |

On a repeat back-to-back `throughput` pass after the final edit, the updated build measured `111.46 chunks/s` (`2,592.9 ms` total, `p50 = 128.9 ms`, `p95 = 217.4 ms`, `max = 334.5 ms`), and peak RSS across the 16 workers dropped from `595,336 KiB` before to `544,560 KiB` (`537,248 KiB` on the repeat) after.

What changed:

- Added `ShardedBoundedCache` (`32` shards, two-generation FIFO eviction, shard locks released before any computation) and `SharedChunkCaches` (`Arc`-shared across `VanillaWorker::new` workers and `bench_vanilla_chunks --mode throughput`, with a private instance for single-generator tools and tests). Total worst-case shared capacity across all eight caches is bounded at roughly `157 MiB`: `chunk_density` (`192` chunks / `144 MiB` max), `masks` (`256` chunks / `~6 MiB` max), `chunk_biomes` (`512` chunks / `~3.5 MiB` max), `ocean_floor_maps` (`512` chunks / `1 MiB` max), `surface_height_maps` (`512` chunks / `1 MiB` max), `biomes` point cache (`8,192` cells / `~512 KiB` max), `ocean_floor_cols` (`16,384` columns / `~512 KiB` max), and `surface_heights` (`16,384` columns / `~512 KiB` max).
- Each generator keeps its lock-free thread-local L1 `BoundedCache`s and `Rc`-based density trees while consulting `SharedChunkCaches` on L1 misses before computing.
- `ChunkBiomes` stores the `4 × (height/4) × 4` `u16` quart palette slots alongside the sorted `region` slice (`Arc<[Arc<str>]>`) so `VanillaGenerator::biome` serves in-range chunk queries in `O(1)`, and `build_decorated_chunk` populates `chunk_biomes` before `base_column_ids_with_heights` and publishes completed `256`-column `surface_height_maps` and `ocean_floor_maps` once the base columns finish.

Evidence and remaining profile: `81/81` chunk packets around spawn (written by the since removed `prepare_preview_cache` tool, seed `2026`, radius `4`) are byte-identical to the `upstream/main` golden set; the ignored `shared_worker_caches_encode_identically_to_private_generator` test confirms `8` shared-cache workers produce byte-identical packets across a `5 × 5` square (`25` chunks) compared with a private `VanillaGenerator::new`; all `978` non-ignored workspace tests pass (`65` ignored), and all `64` ignored data-root tests pass in release mode (the one remaining ignored test requires the operator's local 26.3 save). Before this change, a CPU profile of the 16-worker throughput run (`218B` cycles) showed `44.78 %` in `chunk_density` (driven by neighbour `ocean_floor_height` -> `surface` lookups at `53.67 %` inclusive), `19.16 %` in `BiomePlacement::search`, `14.23 %` in `BiomePlacement::find_column`, `7.32 %` in `NoiseBasedAquifer::substance`, and `3.62 %` in `VanillaGenerator::carved`. After sharing (`52.5B` cycles), the remaining time is spread across `chunk_density` (`31.16 %`, mainly outer halo chunks and startup races on `ocean_floor_height`), `FeatureData::run_chain` (`20.76 %`), `base_column_ids_with_heights` (`16.38 %`, split across `eval_rule` `9.53 %` and `NoiseBasedAquifer::substance` `7.82 %`), `chunk_biomes` (`8.48 %`), and `chunk_adapter` state lookup and packet encoding (`RegistryTables::state` `6.61 %`, `encode_chunk` `6.12 %`).

## Java preview packet compression (19 November 2026)

*Historical: measured on the terrain preview, which was removed in December
2026. The server compresses its packets the same way.*

Method: release build encoding 81 pre-cached data-driven Java 26.3 Overworld
chunk packets (`seed 2026`, radius `4` around `(0, 0)`, operator-provisioned
26.3 worldgen data and chunk registry table) at send time using zlib with
threshold `256` bytes (the vanilla default). Packets were read into memory from
a temporary uncompressed packet cache before timing, then compressed sequentially
and verified to decode back to the exact original packet payloads.

| Metric (81 chunks, threshold 256) | Value |
| --- | ---: |
| Uncompressed total bytes | 6,307,688 (`72,991`–`80,170` per chunk, mean `77,873`) |
| Compressed total bytes | 376,675 (`3,144`–`6,394` per chunk, mean `4,650`) |
| Compressed / uncompressed ratio | 0.0597× (`94.03%` size reduction) |
| Initial pass compression time (fresh buffer per chunk) | 127.862 ms total (`1.579 ms/chunk`) |
| Repeat pass compression time (5 passes, reused buffer) | 78.33–95.95 ms total, mean 82.170 ms (`1.014 ms/chunk`) |

This measures local send-time CPU compression and wire byte sizes only; it does
not measure socket I/O, network transport, or real-client decoding latency.

## Playable server under bot load (22 November 2026)

Release build of commit `a06ff8f` with Rust 1.98.1 on Linux 7.0.12-201.fc44.x86_64,
13th Gen Intel Core i7-13650HX (20 logical CPUs), 23 GiB RAM; server and bots on
the same machine over loopback. Server configuration: offline mode, Creative,
view distance 10, compression threshold 256, a fresh default-terrain world (seed
2026) for each run, the real 26.3 registry files. One 60-second run per row.

Client mix: headless test bots (a local benchmarking tool, not part of RustMC; this table is a historical measurement). Every bot joins at once, walks a
circle of radius 8 around the spawn at walking speed (4.317 blocks/s, one
position packet per tick), sends a chat message every 10 s, acknowledges chunk
batches and answers keep-alives. All bots stay within 16 blocks of each other,
so every bot sees every other one move every tick: the clustered,
movement-heavy case. Bots do not build, there are no other entities, and the
world is otherwise idle. Tick times come from the server's own `tick_stats`
events (two 30-second intervals per run); CPU and memory from `/proc`.

| Bots | Login p50 / max (ms) | First chunk batch p50 (ms) | Others' updates per bot per s | Mean tick (ms) | Worst tick (ms) | Ticks over 50 ms | Server CPU (% of one core) | Server RSS (MiB) | Disconnects |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 28.9 / 28.9 | 133.8 | 0 | 0.04 | 0.26 | 0 | 19.2 | 126.7 | 0 |
| 10 | 27.0 / 27.3 | 131.8 | 165.8 | 0.41 | 0.84 | 0 | 21.5 | 126.8 | 0 |
| 20 | 26.9 / 29.2 | 134.0 | 350.1 | 0.95 | 7.27 | 0 | 39.8 | 133.2 | 0 |
| 50 | 41.7 / 56.3 | 148.4 | 977.2 | 3.03 | 7.75 | 0 | 126.0 | 152.8 | 0 |

Every bot received about 868 chunks (the 441 of its view plus those entered while
walking). No bot was teleported back by the movement checks. Before movement
packets were shared between viewers, the same 20- and 50-bot runs measured a
mean tick of 2.1 and 11 ms.

What this does not show: capacity with players spread over the world (more
chunks loaded and generated), with building, mobs or redstone, over real
networks, or with real clients. One run per row is not enough for tail
latencies; the worst-tick column is the largest of 1,200 ticks. Tick time grows
faster than linearly with clustered players because each moved player is sent to
every other one.

## Chunk engine of the playable server (16 December 2026)

Release build with fat LTO and `-C target-cpu=x86-64-v3`, Rust 1.98.1, Linux
7.3.6, 13th Gen Intel Core i7-13650HX (6 performance and 8 efficiency cores,
20 threads), 23 GiB RAM. The machine ran in its `low-power` platform profile
with turbo off (at most 2.6 GHz), so these are not the processor's best
numbers. Seed 2026, the vanilla generator, nothing generated beforehand.

**Engine alone** (ignored test `engine_speed`): from the request to the last
encoded packet, including terrain, decoration, light and encoding, and the
margin of three chunks around the view that decoration and light need.

| Workers | Chunks | Chunks per second |
| ---: | ---: | ---: |
| 1 | 2,401 | 223 |
| 20 | 625 | 2,030 to 2,077 |
| 20 | 2,401 | 2,566 to 2,582 |

The same test in the `performance` profile with turbo on (up to 4.9 GHz on the
fastest cores), three runs in a row on battery:

| Workers | Chunks | Chunks per second |
| ---: | ---: | ---: |
| 1 | 169 | 245 to 249 |
| 20 | 625 | 3,537 to 3,599 |
| 20 | 2,401 | 3,734 to 4,448 |

Each of these runs lasts under a second and the processor reached 97 °C, so
they show a burst, not a rate held for minutes.

The generator this replaces, in the `low-power` profile, reached 115 chunks per second with 16 workers on
the same machine, without trees or light.

## Servers compared (16 December 2026)

The same machine in the `performance` profile with turbo on. Every server ran
under the same limits: 4 GB of memory without swap (Java with a 3 GB heap),
seed 2026, view distance 12, an empty world on a memory disk, default settings
otherwise. One bot, on two threads the server could not use, joins and waits
for its whole view, then flies straight ahead at 40 blocks per second for 30
seconds. Servers took turns in a changed order, with 20 seconds of rest.
Medians; CPU time and memory are the whole server process.

With 18 threads, three runs each:

| Server | Full view | CPU time | Peak memory | Ready after | CPU when idle | CPU time of the flight |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| RustMC, vanilla terrain | 0.53 s | 3.7 s | 461 MB | 0.1 s | 0.1% | 8.7 s |
| SteelMC 0.17.2 | 0.92 s | 11.4 s | 679 MB | 0.4 s | 4.2% | 32.9 s |
| Official server 26.3 | 7.95 s | 64.0 s | 1,648 MB | 6.9 s | 14.0% | 93.4 s |
| CanvasMC 26.3 build 1063 | 9.20 s | 53.2 s | 2,012 MB | 7.2 s | 25.0% | 58.8 s |
| Pumpkin 0.2.0 (d952984) | 23.24 s | 210.2 s | 498 MB | 0.2 s | 9.6% | 170.4 s |

With 4 threads (two performance cores), two runs each. "Complete in flight" is
the share of ticks with every chunk within 8 of the player loaded:

| With 4 threads | Full view | CPU time | Peak memory | Complete in flight |
| --- | ---: | ---: | ---: | ---: |
| RustMC, vanilla terrain | 1.0 s | 3.0 s | 420 MB | 100% |
| SteelMC 0.17.2 | 3.0 s | 10.4 s | 390 MB | 100% |
| Official server 26.3 | 14.5 s | 61.4 s | 1,477 MB | 100% |
| CanvasMC 26.3 build 1063 | 15.0 s | 47.7 s | 1,688 MB | 40% |
| Pumpkin 0.2.0 (d952984) | 27.3 s | 56.2 s | 475 MB | 62% |

With 18 threads every server except Pumpkin (63%) kept the view complete. Two
other seeds took RustMC 0.51 and 0.55 s. RustMC was built without options for
the processor; with `-C target-cpu=x86-64-v3` one run took 0.52 s.

What this does not show:

- The other servers also create structures, run mobs and redstone and more,
  which RustMC does not. The official server without structures and mobs took
  7.2 s instead of 7.95 s, so this explains little of the loading time, but it
  matters for the idle numbers.
- An unrelated program kept one thread busy during all runs, and the processor
  was at 90 to 98 °C.
- The bot unpacks only the position of a chunk. A real client also needs time
  to build what it draws.
- RustMC has no simulation distance; the Java servers used 5, SteelMC and
  Pumpkin their defaults.

## Memory while exploring (23 December 2026)

Creative flights at 180 blocks a second through a new world (seed 2026, view
distance 12), on the development computer. Memory is that of the whole server
process. One run each, so differences of a few percent mean nothing.

| | Before | After |
| --- | --- | --- |
| One player, 20 seconds: at the end | 687 MB | 589 MB |
| One player: highest | 688 MB | 590 MB |
| One player: CPU time | 26.9 s | 26.6 s |
| Eight players in different directions, 14 seconds: at the end | 3,903 MB | 3,195 MB |
| Eight players: CPU time per chunk | 7.5 ms | 7.7 ms |

Workers now make every chunk in the same buffers and keep exact copies, and the
empty sky above a chunk is not kept. 3,125 chunks in five places were sent byte for
byte as before. A smaller store of climate values (1,024 chunks instead of 4,096)
would save another 50 MB for one player, but with eight it made each chunk cost 60%
more CPU time, so it was left alone.

### Giving memory back

What was left after that was mostly memory the server had freed, but the usual memory
manager of Linux (glibc) kept. On Linux RustMC now uses jemalloc. Same computer, on
the version above; the eight players flew 80 blocks a second for 25 seconds:

| | glibc | jemalloc |
| --- | --- | --- |
| One player, 18 seconds after the flight (two runs) | 591, 590 MB | 392, 376 MB |
| One player: highest | 605 MB | 607 MB |
| One player: CPU time | 27.6, 27.5 s | 27.0, 27.1 s |
| Eight players, 15 seconds after the flight | 2,165 MB | 1,096 MB |
| Eight players: highest | 2,166 MB | 2,121 MB |
| Eight players: CPU time per chunk | 15.1 ms | 15.5 ms |
| 8 seconds after all eight left | 2,166 MB | 583 MB |

The highest value stays the same, so a server still needs room for it. mimalloc was
tried too: 656 MB after the flight of one player, with 10% more CPU time.

### Several explorers

Eight players cost far more CPU time per chunk than one. The engine kept 1,024
half-made pieces for the chunks next to them, for all players together, so terrain at
the edge of every view was made again for each new row. Now it keeps 512 more for each
further player, up to 8,192. The flight of eight players from above, one run each:

| | 1,024 pieces | 4,608 pieces |
| --- | --- | --- |
| CPU time per chunk | 15.5 ms | 5.6 ms |
| 15 seconds after the flight | 1,096 MB | 1,313 MB |
| Highest | 2,121 MB | 2,262 MB |

One player costs the same as before.

## Hundreds of players (23 December 2026)

Test players that join and then walk about, all at once, each within 20 blocks of
where it started: in one place 64 blocks wide, where everybody sees everybody, or
spread over 2,500 blocks. View distance 10, seed 2026, a new world, 30 seconds. The
server and the players shared one computer with 20 threads, so a server with players
elsewhere does a little better. One run each. A tick may take 50 ms.

| | Before | After |
| --- | --- | --- |
| 500 in one place: mean tick, joining included | 26.1 ms | 8.4 ms |
| 500 in one place: processor of the server | 5.6 threads | 1.1 threads |
| 500 in one place: packets each player got per second | 4,874 | 9,305 |
| 300 spread out: mean tick after joining | 10.5 ms | 4.5 ms |
| 300 spread out: processor of the server | 1.6 threads | 1.3 threads |

Nobody was disconnected in any run. In one place 500 players need about 1 GB of
memory; 300 spread out needed 5.2 GB, because the server keeps 27,000 chunks for them.

The moves of the players in one chunk are now queued once for all who see it, all that
waits for a player is written in one go, and a player who has every chunk of the view
is not looked at again.

Joining got cheaper after that: a chunk is compressed once, when it is made, and not
again for every player, and a player who waits for chunks is no longer compared with the
whole view every tick. Players who all join in one place, within three seconds:

| | Before | After |
| --- | --- | --- |
| 100 players: processor time per player, first 13 s | 140 ms | 59 ms |
| 500 players: processor time per player, first 15 s | 134 ms | 51 ms |
| 500 players: longest tick, three runs each | 136 to 165 ms | 26 to 54 ms |
| 500 players: mean tick, joining included | 10.0 ms | 7.0 ms |
| 300 spread out: memory | 5.2 GB | 3.6 GB |

One player alone has the whole view after 0.40 s, as before (three new worlds each).

What this does not show: the test players do not fight, build or look into chests, and
there were few animals and monsters around.
