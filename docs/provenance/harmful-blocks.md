# Harmful blocks and fluids

What the official Java 26.3 server does to a player in lava, fire, water and
walls, and how it was found out (22 December 2026).

## How it was measured

A datapack on the official server ran a function every tick that stored the
health, `Air`, `Fire` and `HurtTime` of one player. Each scene set blocks
around the standing player, let the server run at 100 ticks per second and
then took them away. The packets the player's own client received were read at
the same time. The player had 1,024 health and natural healing was off.

## What it showed

| Scene | Result |
| --- | --- |
| Lava, source or flowing | 4 damage at once and every 10 ticks; `Fire` set to 300 |
| After leaving lava | `Fire` falls by 1 per tick; 1 damage whenever it is a multiple of 20 |
| Fire, soul fire | 1 or 2 damage every 10 ticks; `Fire` rises from -20 by 1 per tick and becomes 160 at 0; then it stays or rises by 1 |
| Fire for 3 ticks | 1 damage, then `Fire` returns to -20 |
| Water | `Fire` becomes -20 at once, with the extinguishing sound |
| Eyes under water | `Air` falls from 300 by 1 per tick; at -20 it becomes 0 and 2 damage is dealt |
| Out of water | `Air` rises by 4 per tick up to 300 |
| Water level 4 at head height | no air lost; level 1 and falling water: air lost |
| Kelp, seagrass | air lost as in water; a bubble column: none |
| Campfire, soul campfire | 1 or 2 damage every 10 ticks, no `Fire`; unlit: none |
| Magma block underfoot | 1 damage every 10 ticks; also on its edge over air; not when a nearer block holds the player |
| Cactus | 1 damage every 10 ticks |
| Stone at feet and head height | 1 damage every 10 ticks |
| Block at head height only, or beside the head | 1 damage once: the player then drops to a crawl, clear of the block. A block beside counts from 0.24 before its face |
| Lava beside the player | counts when the 0.6 wide box reaches into its cell |
| Campfire, then lava 3 ticks later | 3 damage (the part above the campfire's 1), then 4 every 10 ticks from the first hit |
| Iron chestplate and leggings | lava 2.56 instead of 4, cactus 0.59 instead of 1 |
| Creative | no air lost, no damage |

Each kind of hit sends `Damage Event` with its damage type and no attacker.
Lava also plays `entity.generic.burn` (volume 0.4, pitch 2.0 to 2.4). The
burning flag (bit `0x01` of entity data entry 0) follows `Fire` above 0, and
entry 1 carries `Air`.

## Which blocks suffocate

The default state of each of 1,283 blocks (all but the three portals) was put
at head height and the health lost in 14 ticks was recorded. The rule in
`server/game/harm.rs` is: a full block of the `causes_suffocation` tag, except
leaves, `impermeable` blocks other than barriers, copper grates, chorus
flowers and mangrove roots, plus soul sand, mud, farmland and dirt paths. It
gave the recorded answer for 1,274 blocks. The nine others (lectern and eight
light blue blocks) were recorded as hurting in the long run and did no damage
when each was tried again on its own, as the rule says.

## Read, not measured

- A player who does not fit standing crouches, and one who does not fit
  crouching crawls, with the eyes 0.4 above the feet; one who does not fit
  even crawling stays as they are (minecraft.wiki `Player`,
  hitbox).
- Sneaking keeps a player safe on magma (minecraft.wiki `Magma Block`).
- Exhaustion and whether armor helps come from the damage type files and the
  `bypasses_armor` tag of the official data report.
- Death messages are the English texts of the official language file.
