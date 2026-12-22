# Animals and monsters

Part of the [sources](../PROVENANCE.md) of RustMC.

## Cow animal behavior and protocol packets (17 December 2026)

Measured directly on the official Java 26.3 server with a test client sending
`interact` (ID 26) and `attack` (ID 1) packets and inspecting `add_entity`,
`set_entity_data`, `entity_event`, `damage_event`, `sound`, and
`remove_entities` responses:

- **Entity type and metadata.** `minecraft:cow` has entity type ID `30` in
  `reports/registries.json`. Adult cow `set_entity_data` encodes index `9`
  (Float, type `3`) = `10.0` (`09 03 41 20 00 00 ff`); baby cow adds index `16`
  (Boolean, type `8`) = `true` (`09 03 41 20 00 00 10 08 01 ff`); dying cow
  encodes Pose index `6` (serializer `20`) = `7` (`DYING`) and health `0.0`
  (`06 14 07 09 03 00 00 00 00 ff`).
- **26.3 `interact` and `attack` wire layouts.** Verified live against Official
  26.3: `serverbound::INTERACT` (ID 26) is `entity_id: VarInt` + `hand: VarInt`
  (`0` main, `1` offhand) + `location: LpVec3` + `using_secondary: bool`;
  `serverbound::ATTACK` (ID 1) is `entity_id: VarInt`.
- **Feeding, breeding, milking, and drops.** Verified live on Official 26.3:
  feeding `minecraft:wheat` emits `Entity Event 18` (`0x12`) and consumes 1
  wheat in Survival; two fed adults breed a baby cow with `is_baby = true`;
  interacting with an adult cow using `minecraft:bucket` replaces it with
  `minecraft:milk_bucket`; attacking emits `damage_event`, `entity.cow.hurt`
  (volume `0.4`), and updated health; killing emits `Entity Event 3`,
  `entity.cow.death`, drops `0..=2` `minecraft:leather` and `1..=3`
  `minecraft:beef` for adults (`data/minecraft/loot_table/entities/cow.json`)
  and `0` drops for babies, and sends `remove_entities` after 20 ticks.

## Pig, sheep, and chicken packets and behavior (17 December 2026)

Measured live on the official Java 26.3 server alongside `reports/registries.json`:

- **Entity type IDs and metadata.** `minecraft:pig = 101` (10.0 HP,
  `09 03 41 20 00 00 ff`), `minecraft:sheep = 114` (8.0 HP,
  `09 03 41 00 00 00 ff`), `minecraft:chicken = 26` (4.0 HP,
  `09 03 40 80 00 00 ff`), all sharing index `16` (Boolean `is_baby`).
- **Sheep wool metadata.** Index `18` (`0x12`), serializer `0` (Byte):
  `(sheared << 4) | (color & 0x0F)`. Verified live: red unsheared (`Color=14`)
  sends `12 00 0e`; red sheared sends `12 00 1e`; white sheared sends `12 00 10`.
- **Interactions and sounds.** Sound IDs verified from `reports/registries.json`:
  `entity.sheep.shear`, `entity.chicken.egg`, and per-species
  `ambient`/`hurt`/`death` events. Shearing an unsheared adult sheep drops
  `1..=3` matching `<color>_wool` and flips the sheared bit; grazing a grass
  block converts it to `minecraft:dirt` (`Entity Event 10`) and regrows wool.

## Hostile monsters, equipment, motion, and explosions (17 December 2026)

Measured live on the official Java 26.3 server alongside `reports/registries.json`
and `reports/packets.json`:

- **Entity type IDs and metadata.** `minecraft:zombie = 154` (20.0 HP, on-fire
  flag index `0` byte `0x01`), `minecraft:skeleton = 118` (20.0 HP),
  `minecraft:spider = 127` (16.0 HP), `minecraft:creeper = 32` (20.0 HP, swell
  direction index `16` VarInt `-1` idle / `1` swelling), `minecraft:arrow = 6`.
- **`Set Equipment` (`104`).** Verified live for a spawned skeleton holding a
  bow (`minecraft:bow = 1008`): `1f 00 01 f0 07 00 00` (`eid: VarInt`,
  `slot: 0x00` MAINHAND last, `count: 1`, `item_id: 1008`, `0` added, `0` removed).
- **`Set Entity Motion` (`103`).** Verified live: `eid: VarInt` + `LpVec3`.
- **`Change Difficulty` (`10`).** Verified live: `difficulty: u8 (0..=3)` + `locked: bool` (`02 00` for Normal).
- **`Explode` (`36`).** Verified live from an ignited creeper detonation
  (82 bytes with player knockback): `center: 3×f64`, `radius: f32` (`3.0`),
  `block_count: i32`, `player_knockback: Option<3×f64>`,
  `explosion_particle: VarInt` (`29` = `explosion_emitter`),
  `explosion_sound: VarInt(id + 1)` (`703 + 1 = 704` = `entity.generic.explode`),
  2-entry weighted block particle list (`69` `poof` scale `0.5` speed `1.0` w `1`,
  `72` `smoke` scale `1.0` speed `1.0` w `1`), and trailing `0x01`.

## Monsters going away (22 December 2026)

Zombies, skeletons, creepers, spiders and husks were summoned at set distances
from one player on a flat world at midnight, with no speed, and counted while
the server ran faster.

| Scene | Result |
| --- | --- |
| 128.0 blocks from the player | stays |
| 128.05 blocks, or 130 straight up | gone at once |
| 20 or 31 blocks, for 3,000 ticks | stays |
| 24 zombies at 40 blocks | none gone before 600 ticks; 21, 9, 3 and 0 left after about 700, 1,200, 2,000 and 3,000 |
| 168 zombies at 40 blocks | 71 left after 800 ticks and 24 after 1,600, close to a chance of 1 in 800 per tick |
| Only a spectator | none gone |
| `PersistenceRequired` at 150 blocks | stays |
| `CustomName` only, or `CanPickUpLoot`, at 150 blocks | gone |

The reset of the 600 ticks when a monster is hit, and that a monster in bright
light counts them faster, are from minecraft.wiki `Spawn` (despawning); the
second is not done.
