# RustMC

[![Build and tests](https://github.com/RustMC/RustMC/actions/workflows/ci.yml/badge.svg)](https://github.com/RustMC/RustMC/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
![Minecraft Java 26.3](https://img.shields.io/badge/Minecraft%20Java-26.3-3c8527)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/8h6gsAFHTP)

A Minecraft server written from scratch in Rust. Join it with the normal
Minecraft Java 26.3 client, no mods needed.

**[Website](https://rustmc.github.io/rustmc.docs.io/)** | **[Where it is now](docs/STAGE.md)** | **[Quick start](docs/QUICK_START.md)** | **[Contribute](CONTRIBUTING.md)** | **[Discord](https://discord.gg/8h6gsAFHTP)**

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
cannot join. [Where RustMC is now](docs/STAGE.md) has the full list and what comes
next.

## Quick start

Download the [latest release](https://github.com/RustMC/RustMC/releases) for Linux
or Windows, unpack it into a folder of its own and run it there. The very first
start also needs Java 25.

```sh
./rustmc-server nogui
```

It works like the official server: the first start writes `eula.txt` and
`server.properties`. Agree to the EULA, run it again, and join `localhost` with
Minecraft 26.3. RustMC contains none of Mojang's files; it prepares what it
needs from Mojang's own download.

To build it yourself, see [CONTRIBUTING.md](CONTRIBUTING.md). The
[quick start](docs/QUICK_START.md) explains the settings, what to do if
joining fails, and how to use it with Pterodactyl.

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

| If you want to | Read |
| --- | --- |
| **Run a server** | [Quick start](docs/QUICK_START.md), [settings](docs/SERVER.md), [commands](docs/COMMANDS.md) |
| **See where it stands** | [Stage](docs/STAGE.md), [benchmarks](docs/BENCHMARKS.md), [changelog](CHANGELOG.md) |
| **Everything else** | [All pages](docs/README.md), or the [website](https://rustmc.github.io/rustmc.docs.io/) |

## Contributing

Bug reports, testing, documentation and code are all welcome.
[CONTRIBUTING.md](CONTRIBUTING.md) shows how to start, and the
[open issues](https://github.com/RustMC/RustMC/issues) show what is needed.
Questions and ideas are welcome on [Discord](https://discord.gg/8h6gsAFHTP). Everyone follows the
[code of conduct](CODE_OF_CONDUCT.md). Please report
security problems [privately](SECURITY.md).

## License

RustMC is licensed under [Apache 2.0](LICENSE). It is written independently, from
public documentation, Mojang's data files and observed behavior;
[PROVENANCE.md](docs/PROVENANCE.md) lists the sources.

RustMC is not an official Minecraft product. It is not approved by or associated
with Mojang or Microsoft.
