# Running the playable server

The playable server is the shared multiplayer world: login (offline or
online mode), terrain streaming, saving, block play, other players, chat and
commands. With a TOML configuration it is configured by a `[server]` table.
What it does and does not do yet is tracked in [STAGE.md](STAGE.md) and
[PARITY.md](PARITY.md).

## Inputs prepared from the official server

`rustmc-server` without a configuration file prepares all of this by itself;
see [QUICK_START.md](QUICK_START.md). This page is for running it with a TOML
configuration instead.

The server reads ids and item facts from files generated locally from the
official Java 26.3 server, never from the repository. Follow the preparation
steps in [DEVELOPMENT.md](DEVELOPMENT.md#preparing-the-official-data-by-hand) to produce:

- the registry manifest (`registries.toml`);
- the chunk registry table (`chunk-registry-26.3.json`, from
  `prepare_chunk_registry`);
- the data generator's reports directory, which holds `registries.json` and
  `minecraft/components/item/`.

## Example

```toml
schema_version = 1

[server]
bind_address = "0.0.0.0"
port = 25565
online_mode = true
max_players = 20
registry_manifest = "/path/to/registries.toml"
registry_table = "/path/to/chunk-registry-26.3.json"
registries_report = "/path/to/reports/generated/reports/registries.json"
world_dir = "world"
```

Run it with `cargo run --release -p rustmc-server --locked -- --run server.toml`.
Lines typed on standard input run as console commands at the highest
permission level; `stop` saves and shuts down, as does Ctrl-C.

## Keys

Unknown keys are rejected. Names follow vanilla's `server.properties` with
underscores (`online-mode` becomes `online_mode`).

| Key | Default | Meaning |
| --- | --- | --- |
| `registry_manifest` | required | Registry identifier manifest prepared from the official server. |
| `registry_table` | required | Block-state and biome id table prepared from the official reports. |
| `registries_report` | required | The official `reports/registries.json` (item and entity ids). |
| `item_components` | `minecraft/components/item` beside `registries_report` | The official per-item component reports; stack sizes come from here. |
| `loot_data` | the `data` directory next to the reports | The official `data` directory with the loot tables; without them, broken blocks drop nothing. |
| `bind_address` | `0.0.0.0` | Address to listen on. |
| `port` | `25565` | TCP port; `0` picks a free one. |
| `online_mode` | `true` | Verify players with the session server; `false` gives offline UUIDs. |
| `max_players` | `20` | Players allowed at once, 1 to 1,000. |
| `motd` | `A Minecraft Server` | Server list message, at most 256 bytes. |
| `network_compression_threshold` | `256` | Packet size from which packets are compressed; a negative value disables compression. |
| `view_distance` | `10` | Chunks around each player, 2 to 32; a client asking for less gets less. |
| `game_mode` | `survival` | Game mode of new players: `survival`, `creative`, `adventure` or `spectator`. |
| `difficulty` | `easy` | `peaceful`, `easy`, `normal` or `hard`. |
| `worldgen_data` | the directory above `registries_report`'s | Where the generator finds `data/`, `reports/blocks.json` and the biome table. |
| `seed` | `0` | Seed of a new world; a saved world keeps its own. |
| `world_dir` | `world` | Directory of the saved world, in the 26.3 Anvil layout. |
| `ops_file` | `ops.json` | Operator list in vanilla's `ops.json` format. |
| `whitelist` | `false` | Only players in `whitelist_file`, and operators, may join. |
| `enforce_whitelist` | `false` | Turning the whitelist on or reloading it disconnects players who are not on it. |
| `enforce_secure_profile` | `true` | In online mode, players whose client has no chat key cannot chat. |
| `chat_spam_threshold_seconds` | `10` | Each message adds one second to a player's count and each second takes one away; at this count they are disconnected. Operators have no limit. `0` turns it off. |
| `command_spam_threshold_seconds` | `10` | The same for commands, with their own count. |
| `whitelist_file` | `whitelist.json` | Whitelist in vanilla's format. |
| `banned_players_file` | `banned-players.json` | Player bans in vanilla's format. |
| `banned_ips_file` | `banned-ips.json` | Address bans in vanilla's format. |
| `autosave_interval_seconds` | `300` | Seconds between saves, 10 to 3,600; edits in between are kept by the journal. |
| `generation_workers` | cores minus one | Chunk generation threads, 1 to 64. |
| `session_server` | Mojang's | Session server base URL for online mode. |
| `profile_server` | Mojang's | Where online mode looks up the names of players who are away. |
| `max_packet_bytes` | protocol maximum | Largest serverbound packet after decompression, from 1,024. |
| `read_bytes_per_second` | `1048576` | Read rate allowed per connection, 4,096 to 16,777,216. |
| `login_timeout_ms` | `30000` | Time from first byte to joining, 1,000 to 120,000. |
| `outbound_queue_packets` | `4096` | Packets queued for one slow client before it is disconnected, 64 to 65,536. |

## Vanilla terrain

New chunks are always the vanilla 26.3 Overworld with biomes, caves, water
and lava, ores, trees, plants and light. It needs the official data
generator's `data/` and `reports/` output (with `blocks.json`) side by side in
`worldgen_data`. Biomes are placed by the generator's report
`reports/biome_parameters/minecraft/overworld.json`. None of these files are in
the repository. Structures (villages, mineshafts, strongholds) are not generated.

Building with `RUSTFLAGS="-C target-cpu=x86-64-v3"` lets the noise loops use
AVX2 on processors that have it (Intel since 2013, AMD since 2015); the binary
then does not start on older ones.

## Operators

The first operator is made from the console: type `op <name>`. Operators get
level 4, vanilla's default; levels can be edited in `ops.json`, which uses
vanilla's format, so a list from a vanilla server carries over. The commands
and their levels are in [COMMANDS.md](COMMANDS.md).
