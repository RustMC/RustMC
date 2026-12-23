# RustMC

[![Build and tests](https://github.com/RustMC/RustMC/actions/workflows/ci.yml/badge.svg)](https://github.com/RustMC/RustMC/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
![Minecraft Java 26.3](https://img.shields.io/badge/Minecraft%20Java-26.3-3c8527)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/8h6gsAFHTP)

A Minecraft server written from scratch in Rust. Join it with the normal
Minecraft Java 26.3 client, no mods needed.

**[Website](https://rustmc.in/)** | **[Where it is now](docs/STAGE.md)** | **[Quick start](docs/QUICK_START.md)** | **[Contribute](CONTRIBUTING.md)** | **[Discord](https://discord.gg/8h6gsAFHTP)**

> [!WARNING]
> RustMC is at an early stage. Try it and build on it, but do not use it for a
> world you care about.

## What works

| Area | What you can do |
| --- | --- |
| **World** | The Overworld with biomes, caves, ores, trees, plants and light. About 98% of blocks match worlds made by the official server ([how it is measured](docs/PARITY.md)) |
| **Building** | Breaking and placing blocks; fences, walls and panes that connect; torches, signs and flowers that fall without support; doors, trapdoors, gates, levers and buttons; flowing water and lava; falling sand and gravel |
| **Items** | The full inventory, crafting with the recipe book, chests, barrels and furnaces |
| **Survival** | Tools that wear out, hunger and food, experience, armor slots, fall damage, lava, fire, drowning, suffocation and freezing, death and respawning |
| **Mobs** | Cows, pigs, sheep and chickens; zombies, skeletons, spiders and creepers. Lava, fire, water, cold and falls hurt them too |
| **Multiplayer** | Players chat, with signed messages, and see each other move, sneak, swing, hold items and wear armor. Offline mode works; online mode is built but not yet tried with a real account |
| **Running it** | `server.properties`, operators, a whitelist, bans of players and IP addresses, and [commands](docs/COMMANDS.md). Worlds and players are saved in Minecraft's own file formats |

[Where RustMC is now](docs/STAGE.md) says more, and what comes next.

**Not there yet:** redstone, enchanting and brewing, villages and other
structures, weather, the Nether and the End, and all other mobs. Bedrock Edition
cannot join.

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
| **Run a server** | [Quick start](docs/QUICK_START.md), [hosting, backups and safety](docs/HOSTING.md), [settings](docs/SERVER.md), [commands](docs/COMMANDS.md) |
| **See where it stands** | [Stage](docs/STAGE.md), [benchmarks](docs/BENCHMARKS.md), [changelog](CHANGELOG.md) |
| **Everything else** | [All pages](docs/README.md), or the [website](https://rustmc.in/) |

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
