# Status

Last updated: 16 December 2026.

Progress: 1 of 9 plan phases complete (11%).

The plan has nine phases: 0 review and cleanup, 1 playable core, 2 proof and
hardening, 3 survival basics, 4 mobs and combat, 5 vanilla-accurate terrain, 6
Bedrock, 7 release hardening, 8 plugin API. A phase counts as complete only when
its exit criteria pass; the percentage above is that count, not an estimate of
effort.

## Done

- **Phase 0, review and cleanup** (merged in pull request #140). Every module is
  mapped in [REVIEW.md](REVIEW.md); unreachable subsystems were removed with
  restore points; every source file is under 1,000 lines; production panics
  and duplicated limits were removed.
- **Discovery and preview** (earlier milestones). Java 26.3 status responses, an
  opt-in loopback terrain preview observed in a real 26.3 client, and an opt-in
  data-driven Overworld generator measured against a vanilla save (see
  [PARITY.md](PARITY.md)).

## In progress

- **Phase 1 A, network and sessions** (pull request #141, merged). Offline
  and online-mode login with encryption and session-server verification,
  compression, keep-alive, bounded queues and per-connection limits, covered
  by end-to-end socket tests. Offline mode has been used with the real 26.3
  client; online mode not yet with the real session server.
- **Phase 1 B, world streaming** (pull request #143, merged). Default terrain stored as 26.3 block states, a chunk worker
  pool and per-player streaming with forward priority. A bot measured 625 chunks in 1.3 s at view distance 12.
- **Phase 1 C, persistence** (pull request #144, merged). Anvil region files
  (DataVersion 5023) written atomically, a checksummed block-edit journal
  replayed on start, player files and level data; vanilla 26.3 saves open
  without losing their seed or player tags. An end-to-end test restarts the
  server and finds players and edits intact.
- **Phase 1 D, play** (pull request #145). Server-validated block breaking and
  placing with reach and hitbox checks, broadcast to every player who has the
  chunk; Creative inventory and held slot; players see each other in the tab
  list and as entities that move and disappear; movement is bounded (world
  border, finite numbers, at most 10 blocks per packet). End-to-end tests cover
  two players building and watching each other, and a restart keeping placed
  blocks. Not done: collision with blocks (needs per-state collision shapes,
  which the official reports do not include), item drops and pickups (with
  survival, Phase 3).
- **Phase 1 E, server features**. Chat relayed to
  everyone; commands from players and the console with vanilla permission
  levels and a vanilla-format `ops.json` (see [COMMANDS.md](COMMANDS.md));
  the `[server]` configuration documented in [SERVER.md](SERVER.md); structured
  `event=` logging of joins, leaves, saves, chat and commands. An end-to-end
  test covers an operator and a guest running commands, chat, a kick and
  `/stop`. Not done: the command tree for client suggestions, a literal
  `server.properties` file.

- **Phase 2, proof**. A bot load test (`load_test` in
  `rustmc-tools`) and server-side tick timing; 50 clustered, walking bots on
  one machine kept every tick under 8 ms with no disconnects (see
  [BENCHMARKS.md](BENCHMARKS.md)). The Phase 1 exit criterion (bots log in,
  move, build, run a command, disconnect; restart keeps state; two bots see
  each other) is covered by end-to-end tests and passed against the real 26.3
  data with a release build.

- **Phase 3, survival basics.** Blocks mined in Survival drop what the official
  loot tables give, players pick items up, and health, fall and void damage,
  death and respawning work. Inventories with armor and
  off hand, the selected slot, health and food are saved in the official player
  file format. Every click and key in
  the inventory window, the drop and off-hand keys and putting armor on work.
  Not done: crafting results, experience, hunger, dig times, crafting and other sources of damage.

- **Phase 5, vanilla-accurate terrain.** A new chunk engine generates the 26.3
  Overworld with caves, ores, trees, plants and light for the playable server
  (`terrain = "vanilla"`, see [SERVER.md](SERVER.md)). 98.0 to 98.5% of blocks
  equal worlds made by the official server ([PARITY.md](PARITY.md)), at about
  2,600 to 4,400 chunks per second on a laptop, depending on its power profile
  ([BENCHMARKS.md](BENCHMARKS.md)). Joined and looked at with the real 26.3
  client. Not done: structures, block entities, the Nether and the End.

## Not done

- The open points named under each phase above, and phases 4 and 6 to 8: mobs
  and combat, Bedrock, release hardening and the plugin API.
- Structures, the Nether and the End.

## Known bugs

- Fixed: real 26.3 clients were disconnected with
  "Invalid packet" right after joining, because their teleport confirmation
  carries a position and rotation the server did not expect.

- The CodeQL check on pull request #141 reports hard-coded keys in test code
  (fixed test vectors); they need triage before that request can merge.
  Resolved before #141 merged: test keys are now generated at run time.

## Next

Structures and their block entities, then the rest of survival (Phase 3).
