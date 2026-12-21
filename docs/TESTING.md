# Testing strategy

RustMC is measured against the official Minecraft Java 26.3 server. Tests are
written independently: no Mojang code, assets or data files are checked in.

## What runs on every change

`cargo test --workspace --locked` needs no account, no network and no
Minecraft installation.

| Kind | Where | What it covers |
| --- | --- | --- |
| Unit tests | beside each module | Packet layouts, NBT and region files, recipes, loot, world generation steps, malformed input |
| Server tests | `crates/rustmc-server/src/server/tests/` | The real server on a free local port, with test clients that speak the 26.3 protocol: joining, digging, placing, chests, crafting, mobs, saving and restarting |
| Program tests | `crates/rustmc-server/tests/cli.rs` | The built program: options, configuration errors, exit codes, first start |
| Tool tests | `crates/rustmc-tools` | The comparison and preparation tools |

The server tests use a small terrain generator that exists only in test
builds. A released server always generates the vanilla Overworld.

CI runs them on Linux, Windows and macOS. Slow runners set
`RUSTMC_TEST_TIME_SCALE`, which stretches the time limits of the server tests.

## Tests that need the official data

These are marked `#[ignore]` because the official files may not be
redistributed. Prepare the data as [DEVELOPMENT.md](DEVELOPMENT.md) describes,
then run them with `cargo test -- --ignored`. Most find it through these
variables; the few that need something else say so in the test:

| Variable | Points at |
| --- | --- |
| `RUSTMC_VANILLA_DATA` | The extracted `data/minecraft` and reports |
| `RUSTMC_CHUNK_REGISTRY` | The table written by `prepare_chunk_registry` |
| `RUSTMC_TEST_OFFICIAL_DATA` | An `official-26-3` folder that a first start prepared |

## Comparing with the official server

A behaviour counts as matching vanilla only after the same actions were run on
the official 26.3 server and on RustMC and the results were compared. The
numbers are in [PARITY.md](PARITY.md) and how each was measured is in
[PROVENANCE.md](PROVENANCE.md). These comparisons are run by hand and are not
part of CI, so a number describes the version it was measured on.

## Rules for new tests

- A fix comes with a test that fails without it.
- Wait for the event the test is about, with a generous limit. Do not sleep
  for a fixed time.
- Use port 0 and a folder of the test's own; tests run in parallel.
- Test clients answer the server as a real client does (keep-alives, teleport
  confirmations, chunk batch acknowledgements).
