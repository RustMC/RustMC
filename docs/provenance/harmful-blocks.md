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

## Powder snow

Recorded on 23 December 2026 in the same way, with `TicksFrozen` as well and
at the usual 20 ticks per second.

| Scene | Result |
| --- | --- |
| Any part of the body in powder snow | `TicksFrozen` rises by 1 per tick up to 140 |
| Out of the snow | falls by 2 per tick to 0 |
| At 140 | 1 damage every 40 ticks, damage type `freeze`; none while thawing |
| Beside the snow | counts when the 0.6 wide box reaches into its cell (at 1.2999 from its far side, not at 1.31) |
| One piece of leather armor, each of the four | does not freeze; put on while frozen, thaws even in the snow. An iron chestplate changes nothing |
| Creative | freezes in the same way, no damage. Spectators do not freeze |
| Fire or lava touched while frozen | `TicksFrozen` becomes 0 at once |
| Burning, then in snow one or two blocks high | the snow touched breaks (World Event 2001), the fire goes out with the extinguishing sound |
| Burning, touching two snow blocks side by side | only the nearer one breaks |
| Saved | `TicksFrozen` as an Int, left out at 0; the frost goes on after joining again |

Entry 7 of the entity data carries the count (VarInt), to the player and those
who see them. `Update Attributes` tells the player their walking speed whenever
the count changes: base 0.1 with the modifier `minecraft:powder_snow` of
`-0.05 * count / 140` (operation 0), left out at 0 and when there is only air
below the feet. A sprinting player has `minecraft:sprinting` in the same packet
(0.3, operation 2); the packet is also sent when sprinting starts and stops.

RustMC and the official server were then given the same world and the same
walk of eleven scenes, and the packets the client received were compared: the
same counts, damage, speeds and broken blocks. Two differences are left on
purpose: the official server repeats the speed packet while nothing changes,
and it also sends it to other players, who see no difference from it.

Leather armor is the item tag `freeze_immune_wearables` of the official data.
Mobs are not covered: [issue 287](https://github.com/RustMC/RustMC/issues/287).

## Falls

Recorded on 23 December 2026. A player with 1,024 health was put 16 blocks above
a floor and sent the moves of a falling client, landing on or in each of these:

| Where the fall ends | Damage |
| --- | --- |
| Stone and other blocks | the distance less 3, rounded down: 13 from 16 blocks, 3 from 6.99, 1 from 4.25, 0 from 3.5 |
| Hay, honey | a fifth of that: 2 from 15 blocks, 1 from 9, 0 from 4 |
| Bed | half the distance counts: 4 from 15.4 blocks |
| Slime, sneaking or not | none |
| Tip of a dripstone that points up | `(distance + 2.5 - 3) * 2`, damage type `stalagmite`: 29 from 15.3 blocks, 9 from 5, 3 from 2, 1 from 1 |
| Base of a dripstone | as stone |
| Water of any depth, seagrass, waterlogged slab, cobweb, berry bush | none, also when the body only touches them from the side |
| Powder snow, ladder, vines, scaffolding | none when the feet are in them; from the side no difference |
| A cobweb or ladder 8 blocks above the floor | 2 and 5: the fall counts anew from where the body leaves the web, or from the last step that began on the ladder |
| Lava three blocks deep | the distance so far is halved every tick in lava |

At an edge the block nearest to the middle of the player counts, and under a
carpet the block below it (0.2 below the feet).

The same 30 falls were then made on both servers in the same world, and the
damage compared. Which blocks end a fall for the feet is the block tag
`fall_damage_resetting`.

## Read, not measured

- A player who does not fit standing crouches, and one who does not fit
  crouching crawls, with the eyes 0.4 above the feet; one who does not fit
  even crawling stays as they are (minecraft.wiki `Player`,
  hitbox).
- Sneaking keeps a player safe on magma (minecraft.wiki `Magma Block`).
- Exhaustion and whether armor helps come from the damage type files and the
  `bypasses_armor` tag of the official data report.
- Death messages are the English texts of the official language file.
