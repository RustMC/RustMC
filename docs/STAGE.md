# Where RustMC is now

**Stage: early, but playable.** You can join, build, mine and talk with friends
in a world that looks like vanilla. It is not a full survival game yet.

Version 0.2.0 for Minecraft Java 26.3. Last updated 22 December 2026; steps marked "in the
next version" are in the development branch but in no release yet.

| Step | | State |
| ---: | --- | --- |
| 1 | Join, build and play together | Done |
| 2 | Vanilla-style terrain | Done, without structures |
| 3 | Inventory, health and saving | Done |
| 4 | Doors, chests, stairs, water and lava | **In progress**: water, lava, falling blocks, connected fences and walls, and blocks that fall without support in the next version; redstone is missing |
| 5 | Crafting, furnaces, tools and hunger | **In progress**: crafting and furnaces done; tools, hunger and experience in the next version |
| 6 | Animals, then monsters and fighting | Started: four animals and four monsters in the next version |
| 7 | Villages and other structures | Planned |
| 8 | The Nether, then the End | Planned |

## Joining

- [x] Shows up in the server list
- [x] Join with the normal client, in offline mode
- [ ] Join with a checked Minecraft account: built, but not tried with a real one
- [x] Whitelist and player bans (in the next version; bans by IP address are missing)
- [ ] Bedrock Edition

## World

- [x] Biomes, caves, ores, trees, plants and light
- [x] Day and night
- [x] About 98% of blocks match worlds made by the official server ([how it is measured](PARITY.md))
- [ ] Villages, mineshafts, strongholds and other structures
- [ ] Rain, snow and thunder
- [ ] The Nether and the End

## Building

- [x] Break and place blocks, also after a restart
- [x] Creative inventory
- [x] Stairs, logs, slabs, doors and beds placed the way you face and click
- [x] Doors, trapdoors, gates, levers and buttons
- [x] Fences, walls, panes and stair corners that connect (in the next version)
- [x] Torches, rails, signs, doors, carpets and flowers that fall when what holds them is gone (in the next version; vines, cactus, sugar cane and bamboo still stay)
- [x] Chests that join to double chests (in the next version)
- [x] Chests, barrels, the crafting table and furnaces, saved in official chunks
- [x] Water and lava flowing, sand and gravel falling (in the next version)
- [x] Writing on signs, with dyes, glow ink and wax (in the next version)
- [ ] Redstone, crops and growing trees

## Survival

- [x] Health, fall damage, death and respawning
- [x] Lava, fire, drowning, suffocation, magma blocks, cactus and campfires
- [x] Mined blocks drop items, and you pick them up
- [x] The whole inventory, armor slots, off hand and throwing items
- [x] Faster and slower tools that wear out (in the next version)
- [x] Crafting in the 2x2 grid of the inventory and at a 3x3 crafting table, with the recipe book
- [x] Furnaces, smokers and blast furnaces that keep smelting while nobody looks
- [x] Hunger, eating and experience (in the next version)
- [x] Cows, pigs, sheep and chickens; zombies, skeletons, spiders and creepers, and fighting them (in the next version)
- [ ] Enchanting, brewing, sleeping in beds and status effects
- [ ] Villagers and every other animal and monster

## Playing together

- [x] Chat
- [x] [Commands](COMMANDS.md), suggested while you type
- [x] See other players move
- [x] See them sneak, swing an arm, hold items and wear armor, with their skin layers (in the next version)
- [ ] See them sprint, swim and glide

## Running a server

- [x] Worlds and players saved in Minecraft's own formats
- [x] Operators and permission levels
- [x] One command to start, with `server.properties`
- [ ] Pterodactyl: the egg is written, but not tried in a panel yet
- [ ] Plugins

Known problems are in the [issues](https://github.com/RustMC/RustMC/issues).
Talk about what comes next on [Discord](https://discord.gg/8h6gsAFHTP).
