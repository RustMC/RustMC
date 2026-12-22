# Chunk engine and biome placement

Part of the [sources](../PROVENANCE.md) of RustMC.

## Chunk engine (16 December 2026)

`crates/rustmc-server/src/worldgen/` is a new implementation of the 26.3
Overworld written for this project. Its inputs are the official data
generator's output provided by the operator, the facts recorded in sessions 1
to 13 above, and the minecraft.wiki pages named in each module's header. No
code or design was taken from another server; other servers were only run to
measure their loading time.

Where the wiki describes a feature but not the order and ranges of its random
draws (icebergs, for example), the code follows the behaviour of the official
game as generally known, written anew here. These parts are only checked by how
well finished chunks match official worlds.

On 16 December 2026 every Rust file was compared, without comments, with the
sources of SteelMC (9142c96) and Pumpkin (d952984). Runs of 30 or more identical
tokens cover 0.17% and 0.26% of RustMC; SteelMC and Pumpkin share more with each
other. The longest runs are lists the game fixes: colour names, directions and
offset tables. Both projects use copyleft licences (AGPL-3.0 and GPL-3.0), so
none of their code may enter this repository.

It was checked in two ways, both as ignored tests that need the operator's
data:

- `density_and_fluids_match_the_reference`: 0 of 38,016 sampled positions
  differ from the older generator in `crate::vanilla`, which works formulas
  out block by block.
- `official_worlds_have_the_same_blocks`: finished chunks are compared with
  worlds the official 26.3 server generated locally for seeds 2026 and 12345
  (324 chunks each, structures off). Results are in [PARITY.md](../PARITY.md).

Two facts learned from those worlds: surface rules and the biome filter of
features use the biome after the per-block blur, not the biome of the 4x4x4
cell; and everything except `#minecraft:uncarvable` is open to carvers.
A chunk's decoration can depend on whether its neighbours were decorated
first, which in the official server follows loading order, so a complete match
is not possible where features of neighbouring chunks meet.

## Biome placement from the official report (16 December 2026)

The official 26.3 data generator writes
`reports/biome_parameters/minecraft/overworld.json`. Its 7,594 entries were
compared with the table captured in session 6: same order, same biomes, and every
parameter equal after multiplying by 10,000 and rounding. The server now reads the
report, so operators need no captured table; the captured format is still read when
present.

## Block entities in the chunk packet (22 December 2026)

No official report says which blocks have a block entity. One of each of the
1,286 blocks was placed with `/setblock ... strict` on the official 26.3 server,
and the chunk packet of a player who joined afterwards was read:

- 190 blocks are listed, with 47 types. The table in
  `worldgen/blocks/entities.rs` gives the same answer for all 1,286 blocks.
- An entry is the place in the chunk (`x << 4 | z`, one byte), y (two bytes), the
  type number from the official registry report, and what the client needs to
  show as network NBT. Most types, such as chests, heads and bells, have none, and
  a single zero byte stands there.
- Signs carry `front_text`, `back_text` and `is_waxed`.
- What else a client is sent, recorded on 22 December 2026 by giving each kind
  data with `/setblock` (food was put on the campfire by hand) and reading the
  chunk and `Block Entity Data` packets:

  | Type | Tags sent |
  | --- | --- |
  | `banner` | `CustomName`, `patterns`, `components` |
  | `beacon` | `CustomName`, `Levels`, `primary_effect`, `secondary_effect` |
  | `brushable_block` | `item` |
  | `campfire` | `Items` |
  | `conduit` | `Target` |
  | `decorated_pot` | `item`, `sherds` |
  | `end_gateway` | `Age`, `ExactTeleport`, `exit_portal` |
  | `mob_spawner` | its own tags without `SpawnPotentials` and `CustomName` |
  | `shelf` | `Items`, `align_items_to_bottom` |
  | `skull` | `custom_name`, `note_block_sound`, `profile` |
  | `trial_spawner` | `spawn_data` |
  | `vault` | `shared_data` |
  | structure, jigsaw and test blocks | all their own tags |
  | chests and other containers, and the rest | none |

  RustMC sends these from the saved chunk. For 15 blocks built on the official
  server, both servers sent a client the same data.
