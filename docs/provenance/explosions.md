# Explosions

Part of the [sources](../PROVENANCE.md) of RustMC.

## Blocks and drops (22 December 2026)

How an explosion spreads is described on the minecraft.wiki page `Explosion`:
1,352 rays from its middle, each as strong as the power times a random number
from 0.7 to 1.3, losing 0.225 every 0.3 blocks and `(resistance + 0.3) * 0.3` more
inside a block. The numbers below were measured on the official 26.3 server.

- **Blast resistance.** No official report has it. One of each of the 1,283
  blocks that are not air was placed with primed TNT inside it, whose
  `explosion_power` can be set to any number. Halving the range 12 to 16 times
  gave the power that just breaks the block, and so its resistance, to within
  0.3%. For 818 blocks it is the hardness RustMC already had; the fluids and the
  plants that stand in water have 100; the other 458 are in
  `server/game/explosion/blast_resistance.txt`. 25 blocks, from ancient debris to
  bedrock, withstood a power of 128, which means a resistance above 554.
- **Which blocks break.** 64 creepers exploded on floors of dirt, stone, oak
  planks, sand and iron. A test compares how often each block of the dirt, plank
  and stone floors broke with what RustMC does.
- **Drops.** With a creeper (power 3) one in three lasts: 1,064 dirt from 3,225
  blocks, 18 chests from 64. Where a block drops several, each counts for itself:
  3,469 clay balls from 2,645 blocks. This settles what the wiki pages say
  differently about `explosion_decay`: one in the power is the share that lasts.
- **Contents.** All items in chests and furnaces fall out.
- **Two halves.** 48 of 64 doors, 41 of 64 beds and 39 of 64 sunflowers dropped.
  That fits blocks breaking in random order: one in three if the half that has
  the drop goes first, and always if it only lost the other half.
- **Stacks.** What an explosion drops is gathered into stacks of up to 16.
- **Packet.** The number of blocks in `Explode` counts every position the rays
  reached, air too: 277 to 287 over a floor of obsidian.

36 creepers next to a door, a bed, a full chest, clay and stone were then set off
on RustMC, and 72 on the official server, in the same scene:

| Per explosion | RustMC | Official |
| --- | --- | --- |
| Diamonds of 5, sticks of 64 in the chest | 5, 64 | 5, 64 |
| Doors | 0.75 | 0.67 |
| Beds | 0.64 | 0.67 |
| Clay balls | 1.22 | 1.38 |
| Chests | 0.31 | 0.32 |
