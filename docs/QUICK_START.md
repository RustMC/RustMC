# Start a RustMC server

RustMC 0.3.0 is for **Minecraft Java Edition 26.3**. It is an early version: do
not use it for a world you care about. What works and what is missing is in
[STAGE.md](STAGE.md).

You need a 64-bit Linux or Windows computer. Java 25 is needed for the very
first start only; after that the server does not use it.

## Start

Unpack the download into a folder of its own, open a terminal there and run:

```sh
./rustmc-server nogui
```

On Windows: `rustmc-server.exe nogui`

1. The first start writes `eula.txt` and `server.properties` and stops.
2. Read the [Minecraft EULA](https://aka.ms/MinecraftEULA). If you agree,
   change `eula=false` to `eula=true` in `eula.txt`.
3. Run the same command again. This once it downloads the official server from
   Mojang and prepares blocks, items and terrain from it, which takes less than
   a minute on most connections. RustMC contains none of Mojang's files.

When it says `Done`, add `localhost` as a server in Minecraft 26.3 and join.
Type `op <your name>` to be allowed the [commands](COMMANDS.md), and `stop` to
save and quit.

## Settings

`server.properties` has the names you know from the official server:

| Setting | Default | |
| --- | --- | --- |
| `server-port` | `25565` | `--port 25570` on the command line wins over it |
| `server-ip` | | Empty listens on all addresses |
| `online-mode` | `true` | Checks every player's Minecraft account |
| `max-players` | `20` | |
| `motd` | `A Minecraft Server` | The text in the server list |
| `gamemode` | `survival` | For new players |
| `difficulty` | `easy` | `peaceful`, `easy`, `normal` or `hard` |
| `white-list` | `false` | Only players on the [whitelist](COMMANDS.md), and operators, may join |
| `enforce-whitelist` | `false` | Turning the whitelist on also disconnects players who are not on it |
| `enforce-secure-profile` | `true` | With `online-mode`, only players whose game signs their messages can chat; the normal game does |
| `chat-spam-threshold-seconds` | `10` | Players who send about this many messages at once are disconnected, except operators; `0` is no limit |
| `command-spam-threshold-seconds` | `10` | The same for commands |
| `view-distance` | `10` | In chunks, 2 to 32 |
| `level-name` | `world` | The folder of the world |
| `level-seed` | | A number or a word; empty is random. Only for a new world |
| `network-compression-threshold` | `256` | `-1` turns compression off |

Other settings in the file are left alone, but do nothing yet.

## Pterodactyl

Download `egg-rustmc.json` from the release and import it in the admin area
under *Nests*. Then make a server with it as with any other Minecraft server:
the panel asks for the EULA, sets the port and knows when the server is up.
The first start downloads the official data and needs the internet. To update,
stop the server and use *Reinstall Server*: the world and the settings stay.

The egg that came with version 0.3.0 no longer installs. Take the
[current one](https://github.com/RustMC/RustMC/blob/dev/26.3/pterodactyl/egg-rustmc.json).

## Good to know

- `online-mode=true` has been tested against a stand-in for Mojang's account
  server, not yet with a real account. If joining fails and only people you
  trust can reach the server, set it to `false`.
- RustMC takes the memory it needs. There is no `-Xmx`, which is an option of
  Java.
- For a computer without Java, do the first start on another one and copy the
  folder `official-26-3` next to the server.
- For a new world, change `level-name`.
- Others should join? [HOSTING.md](HOSTING.md) explains running it as a service,
  updates, backups and safety.
- More settings are available with a configuration file; see
  [SERVER.md](SERVER.md).
- Stuck? Ask on [Discord](https://discord.gg/8h6gsAFHTP).
