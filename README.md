# RustMC

[![Build and tests](https://github.com/RustMC/RustMC/actions/workflows/ci.yml/badge.svg)](https://github.com/RustMC/RustMC/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
![Minecraft Java 26.3](https://img.shields.io/badge/Minecraft%20Java-26.3-3c8527)

A Minecraft server written from scratch in Rust. Join it with the normal
Minecraft Java 26.3 client, no mods needed.

[![Joining RustMC, flying at 20 times the normal speed and teleporting](assets/demos/rustmc-0.1.0-2026-12-16.webp)](assets/demos/rustmc-0.1.0-2026-12-16.mp4)

*Joining, flying at 20x speed and teleporting. [Watch the full video](assets/demos/rustmc-0.1.0-2026-12-16.mp4) (35 seconds).*

> [!WARNING]
> RustMC is at an early stage. Try it and build on it, but do not use it for a
> world you care about.

## What works

| Area | What you can do |
| --- | --- |
| **World** | Vanilla-style Overworld with biomes, caves, ores, trees, plants and light. About 98% of blocks match worlds made by the official server |
| **Building** | Breaking and placing blocks, shared live with everyone nearby |
| **Survival** | Block and item drops, the full inventory, armor slots, health, fall damage, death and respawning |
| **Multiplayer** | Players see each other, chat, and join in offline mode. Online mode is built but not yet tried with a real account |
| **Commands** | `/gamemode`, `/tp`, `/give`, `/time`, `/speed`, `/version` and [more](docs/COMMANDS.md), with operator levels |
| **Saving** | Worlds and players are saved in Minecraft's own file formats |

**Not there yet:** crafting, hunger, working doors and chests, flowing water,
mobs, villages and other structures, the Nether and the End. Bedrock Edition
cannot join. [STATUS.md](docs/STATUS.md) has the details and
[known problems](https://github.com/RustMC/RustMC/issues) are in the issues.

## Quick start

There is no download yet; 0.1.0 will be the first. Until then, build it yourself.
You need [Rust](https://rustup.rs), Java 25 (for the setup only) and Mojang's
[26.3 server file](https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar),
which the setup reads ids and terrain data from. RustMC contains none of
Mojang's files, and their [EULA](https://www.minecraft.net/eula) applies.

```sh
cargo build --release --locked
./target/release/rustmc-setup server.jar
./target/release/rustmc-server --run rustmc/server.toml
```

Add `localhost` as a server in Minecraft 26.3 and join. If joining fails with
an account error, see [the notes on online mode](docs/QUICK_START.md#good-to-know).
Type `op <your name>` in the server window to use commands, and `stop` to save
and quit.

## Speed

Time until a joining player has the whole view, at view distance 12 on the same
laptop with 18 threads and 4 GB of memory:

| | RustMC | Official server 26.3 |
| --- | ---: | ---: |
| Whole view loaded | **0.53 s** | 7.95 s |
| Processor time | **3.7 s** | 64.0 s |
| Peak memory | **461 MB** | 1,648 MB |

The official server does more than RustMC: it also makes structures and runs
mobs and redstone. Without structures and mobs it took 7.2 s.
[BENCHMARKS.md](docs/BENCHMARKS.md) has the method, the limits and other servers.

## Documentation

- **Run it:** [quick start](docs/QUICK_START.md), [settings](docs/SERVER.md), [commands](docs/COMMANDS.md)
- **Follow it:** [status](docs/STATUS.md), [how close to vanilla](docs/PARITY.md), [roadmap](ROADMAP.md), [checklist](docs/CHECKLIST.md), [changelog](CHANGELOG.md)
- **Work on it:** [development](docs/DEVELOPMENT.md), [architecture](docs/ARCHITECTURE.md), [testing](docs/TESTING.md), [contributing](CONTRIBUTING.md)

Found a bug or have an idea? [Open an issue](https://github.com/RustMC/RustMC/issues).
Please do not post security problems there; see [SECURITY.md](SECURITY.md).

## License

RustMC is licensed under [Apache 2.0](LICENSE). It is written independently, from
public documentation, Mojang's data files and observed behavior;
[PROVENANCE.md](docs/PROVENANCE.md) lists the sources.

RustMC is not an official Minecraft product. It is not approved by or associated
with Mojang or Microsoft.
