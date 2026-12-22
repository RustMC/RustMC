# Saved files

Part of the [sources](../PROVENANCE.md) of RustMC.

## Anvil chunk storage (21 November 2026)

The chunk codec in `crates/rustmc-server/src/storage/chunk.rs` follows facts
read from the owner's own Java 26.3 single-player save (seed 2026), not from
any server implementation. Only these shape facts were taken; no save data is
in the repository:

- `level.dat` and every chunk carry `DataVersion` 5023; chunks in region files
  use compression type 2 (zlib).
- Overworld regions are stored under `dimensions/minecraft/overworld/region/`
  and player files under `players/data/<uuid>.dat`.
- Chunks hold `xPos`, `zPos`, `yPos`, `Status`, `LastUpdate`, `InhabitedTime`,
  `isLightOn`, `Heightmaps`, `sections`, `block_entities`, `PostProcessing`,
  `structures`, `block_ticks` and `fluid_ticks`; RustMC writes the first seven
  and `sections`, and leaves light and heightmaps for the game to recompute.
- A section's `block_states.palette` is a list of bare state names when no
  state has properties. Otherwise it is a list of compounds: `{id,
  properties}` for states with properties, and `{"": name}` wrapping the
  property-less ones, because an NBT list holds one tag type. Packed `data`
  values never span two longs; block palettes use at least four bits.

The ignored test `vanilla_save_chunks_decode_with_the_real_registry_table`
decodes every chunk of the save's region `r.0.0` with the provisioned 26.3
registry table and checks that re-encoding gives back the same blocks and
biomes. Loading a RustMC-written world in vanilla has not been tried yet.

## Player files (16 December 2026)

A bot joined the official 26.3 server on a local flat world, was given items
from the server console with each component RustMC models, was damaged, and the
world was saved. The player file and the packets the bot received showed:

- Stacks are `id`, `count` and `components`; a count of 1 is written. Inventory
  entries add `Slot` as a byte, 0 to 35. Armor and the off hand are in
  `equipment` under `feet`, `legs`, `chest`, `head` and `offhand`.
- A component equal to the item's default is left out (a goat horn with the
  default instrument has no `components`).
- `Health` and `foodSaturationLevel` are floats, `foodLevel` and
  `SelectedItemSlot` ints, `fall_distance` a double, and `flying` is a byte in
  `abilities`.
- While joining, the server sends Set Held Item and later Set Container Content
  for window 0 with 46 slots and the cursor.

The ignored test `an_official_player_file_survives_a_load_and_a_save` loads and
saves such a file and requires every tag to be unchanged. No game data or saved
file is in the repository.

## Items on the ground (22 December 2026)

On a flat world of the official 26.3 server a bot threw a stack, two items were
summoned from the console (one with no gravity, a name and no end to its life),
and the world was saved with `save-all flush`. Its files showed:

- Entities are in region files of their own, `entities/r.X.Z.mca` next to
  `region/`. A chunk is `DataVersion`, `Position` (chunk x and z as an int
  array) and `Entities`.
- An item has `id`, `UUID` (four ints), `Pos` and `Motion` (three doubles),
  `Item` (`id`, `count`, `components`), `Age` and `PickupDelay` (shorts),
  `Health` (short, 5), `Air` (short, 300), `Fire` (short), `fall_distance`
  (double), `OnGround`, `Invulnerable` (bytes), `PortalCooldown` (int) and
  `Rotation` (two floats). A thrown one also has `Thrower`.
- An `Age` of -32,768 never grows and a `PickupDelay` of 32,767 never runs down.

Exchange in both directions: three stacks thrown on RustMC, which was then
stopped with `kill -9` and started again, were read by the official server with
the right items and counts. A named item that never despawns and a cow, saved by
the official server, were in the file with all their tags after RustMC had
loaded the chunk, shown the item to a player and saved.

## Animals and monsters (22 December 2026)

Cows, a pig, a sheep, a chicken, a zombie, a skeleton, a spider and a creeper were
summoned on the official 26.3 server, and their entity file was read.

- All have `id`, `UUID`, `Pos`, `Motion`, `OnGround`, `Rotation` (two floats: yaw
  and pitch) and `Health` (a float), next to tags such as `Air`, `Fire`,
  `attributes`, `Brain` and `PersistenceRequired`.
- Animals have `Age` (an int, negative while young) and `InLove`; sheep `Color` and
  `Sheared` (bytes); chickens `EggLayTime` (an int); cows, pigs and chickens a
  `variant` and a `sound_variant`.
- A skeleton has its bow in `equipment`, under `mainhand`. A creeper has `Fuse`,
  `ExplosionRadius`, `powered` and `ignited`, and a zombie `IsBaby`.

The file, with a villager and a cow without a will of its own (`NoAI`) in it as
well, was then opened with RustMC. A client saw the eight kinds; the server was
killed, started again and stopped. The official server loaded what RustMC had
written: all eleven were there, with the name of the cow, the color of the sheep
and the bow of the skeleton. RustMC leaves the villager and the `NoAI` cow in the
file as they are and does not show them.
