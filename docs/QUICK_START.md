# Start a RustMC server

RustMC 0.1.0 is for **Minecraft Java Edition 26.3**. It is an early version: do
not use it for a world you care about. What works and what is missing is in
[STATUS.md](STATUS.md).

## What you need

- A 64-bit Linux or Windows computer.
- Java 25, for the setup only. The server itself does not use Java.
- The official Minecraft 26.3 server file, from Mojang:
  <https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar>.
  RustMC contains none of Mojang's data, so the setup reads it from your copy.
  Mojang's [EULA](https://www.minecraft.net/eula) applies to that file.

## Set up once

Unpack the RustMC download, put `server.jar` next to the programs, and run:

```sh
./rustmc-setup server.jar
```

On Windows:

```bat
rustmc-setup.exe server.jar
```

It takes a few seconds and makes a folder `rustmc` with everything the server
needs, a random world seed and the configuration `server.toml`.

## Start

```sh
./rustmc-server --run rustmc/server.toml
```

Then add `localhost` as a server in Minecraft 26.3 and join. Type `stop` to save
and shut down, and `op <your name>` to give yourself the commands in
[COMMANDS.md](COMMANDS.md).

## Good to know

- `online_mode = true` checks every player's Minecraft account. This has been
  tested against a stand-in for Mojang's account server, not yet with a real
  account. If joining fails and only people you trust can reach the server, set
  it to `false`.
- To make a new world, change `seed` and `world_dir` in `server.toml`. A saved
  world keeps its seed.
- All settings are explained in [SERVER.md](SERVER.md).
