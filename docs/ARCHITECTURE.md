# RustMC architecture

One process runs one shared world. "How the server works now" describes the
server as it is. Everything after it is a **proposal**, mainly for running the
game on several threads; none of that is built.

## How the server works now

```
client ─ TCP ─ connection thread ─ intents ─> game loop (one thread, 20 ticks a second)
                      ^                           │        │
                      └──────── packets ──────────┘        ├─> chunk workers (generate, light, encode)
                                                           └─> storage (region files, players, journal)
```

- **Connections** (`net`, `server/connection.rs`) log players in, check the size
  and rate of what they send, and pass their packets on. They never change the
  world.
- **The game loop** (`server/game.rs`) is the only owner of the world and the
  players, so changes happen in one defined order and need no locks. It
  also decodes and checks the packets of players in the world.
- **Chunk workers** (`worldgen`, `server/world`) build chunks from the official
  data without holding up a tick.
- **Storage** (`storage`) reads and writes Minecraft's own file formats. The
  blocks, containers, inventories and items on the ground that change in a
  tick go into one journal together, so after a crash they agree and at most
  the tick in progress is lost. Of an animal or monster the journal has what happened to it, not every step.
- **Rules from data** (`recipes`, `loot`, `item`): what the official data files
  define is read from them instead of being written into the code.

## Ownership and flow, as proposed

A separate Bedrock gateway would own that edition's transport, sessions and
packet checks, and hand the same kind of intents to the game. Plugins and
administration would also enter through checked intents; they would not get
direct access to the world. Logging and metrics observe and never decide
gameplay.

Failures must be explicit: invalid packets and intents are refused, queues have
a limit and a defined answer when they are full, and storage does not report
something as saved before it is.

## Correctness contract
Start parallel simulation with a single-authoritative-writer reference executor. It is an oracle for parallel equivalence, not proof of vanilla correctness; vanilla behavior needs separate versioned observations. Replay records initial state, rules/data versions, seed and random state, tick admission, ordered player/admin intents, and recorded external results. Wall-clock reads, unordered iteration, worker scheduling, and asynchronous completion cannot decide authoritative outcomes. Independent network, compression, and disk work may run outside the serial critical path when safe.

## Pulse–Parcel hypothesis
A **Pulse** is a numbered logical tick with a proposed 50 ms budget when not overloaded. A **Cell** is a candidate ownership unit of undecided size. A **Parcel** temporarily groups cells under one mutable owner. A **Transfer** crosses owners with ordering and visibility that must preserve gameplay semantics. None of this is implemented, and no speed is claimed for it.

- Stale prior-pulse boundary snapshots may delay same-tick mechanics. Prove permitted reads per subsystem; coordinate dependent actions in phase or group them.
- Ordering by source parcel changes with repartition. Define stable semantic order independent of parcel and worker; test against reference execution.
- Parcel-local random streams can change outcomes. Preserve target rule random consumption and replay state through partition changes.
- Dense hotspots may remain serial. Measure before splitting; serialize, group, or coordinate dependencies.
- Global barriers can make one slow parcel stall all. Measure wait and critical path; keep reference fallback.
- Disk queues are finite. Define capacity, admission/pause/fail-safe behavior and never silently drop required saves.
- Migration needs ownership epoch and committed transfer point, with no lost/duplicate actions or changed entity IDs.
- In-process native plugins do not guarantee fault isolation. Runtime and isolation are deferred.

Reject or revise Pulse–Parcel if same-tick, partition-independent replay, migration, recovery, or realistic load evidence fails. See [ADR-0005](decisions/ADR-0005.md).

## Readiness and capacity
Future events are `process_started`, `listeners_bound`, `protocol_ready`, and `world_ready`/first playable join. A bound port proves no playable readiness. Recovery, authentication, spawn preparation, and enabled plugins must be ready before claiming world readiness. A generated immutable Boot Image is a candidate optimization only; compare against simple loading and measure generation, corruption, first-join, and first-chunk costs.

Every future queue needs capacity, admission rule, timeout, and overload behavior. Only proven safe events may be coalesced; required actions, inventory transactions, and durable records cannot be silently dropped. Capacity must be evaluated for spread-out, clustered, movement-heavy, and entity-heavy worlds; no single player maximum is claimed.
