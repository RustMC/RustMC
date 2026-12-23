# Changelog

## 0.4.0 for Minecraft Java 26.3 (23 December 2026)

Safe to open to friends: signed chat, IP bans, checks of how players move, a start on land, and room for many more players.

Stop a server of version 0.3 with `stop` before updating it, and make a [backup](docs/HOSTING.md) first.

- Clicking a block no longer disconnects a player whose client rounded the place of the click to just outside the block.
- A new world starts players on land, at the place the official server chooses for the same seed, and no longer in the middle of an ocean. The place is saved with the world. Worlds from 0.3.0 and earlier keep theirs, and a world of the official server uses its own.
- New players, and players who died, appear spread over the 21 by 21 blocks around it, as on the official server, instead of all on one block. Compasses point at it.
- Skeletons raise their bow before they shoot, wait between shots as on the official server, and aim and hurt as there on each difficulty. They no longer shoot through walls, and shoot when a player comes out from behind one.
- A damaged ban list, for example after a slip while editing it, stops the start with a message that names the file, as on the official server. Before, everybody on it could join again. Entries that cannot be read, and a damaged whitelist, are kept in a file ending in `.damaged` before the next change replaces them.
- `/tp` takes a direction after the place: a rotation, `facing` a place, or `facing entity` a player. Without one, players keep looking where they look. Whole numbers for x and z mean the middle of the block, as on the official server, also for `/summon`.
- Room for more players: with 500 in one place a tick takes a third of the time and the server a fifth of the processor, and moves arrive more smoothly.
- When many players join at once, each costs less than half the processor time, and the game hardly stutters: with 500 at once the longest tick was 26 to 54 ms instead of 136 to 165. Loaded chunks need about a third less memory.
- Several players who explore in different directions cost about a third of the processor time: the terrain at the edge of their view is no longer made again and again.
- Less memory while players explore, and on Linux the server gives unused memory back within seconds: after one long flight it needs about 390 MB instead of 690.
- A [guide](docs/HOSTING.md) shows how to run a server as a service, update it, back it up, keep it safe, and what it stores about players.
- Chat arrives as messages of the player who wrote them, as on the official server: a click on the name starts a whisper command, the mouse over it shows the player, and players can hide or block somebody. `/say` has its own look too.
- Chat is signed: the server checks that a message really is from the account it names, and passes the signature on, so the game no longer marks it as not secure. `enforce-secure-profile` is `true` by default, as on the official server.
- IP bans: `/ban-ip`, `/pardon-ip` and `/banlist ips`, saved in `banned-ips.json` in the official format, so a list from an official server can be used. Everybody who plays from a banned address is disconnected at once.
- The server checks how players move, by the limits of the official server: moves into or through walls and moves that are too far are undone, and players who hover in Survival or move twice in a tick are disconnected.
- The end of a timed ban is shown to the banned player in the way the official server writes it.
- The chat says in yellow when a player joins or leaves.
- The chat setting of each player counts: with "Commands Only" or "Hidden" they no longer get chat, and with "Hidden" they are told that they cannot chat.
- Players who flood the chat or send too many commands at once are disconnected, with the official limits and the settings `chat-spam-threshold-seconds` and `command-spam-threshold-seconds`.
- The Pterodactyl egg installs again. It needs no packages any more, which Debian had stopped serving for the panel's image.
- The log now also says when the server itself disconnected a player, and why.
- Powder snow freezes players as on the official server: they get slower, take damage once frozen through, and stay warm with a piece of leather armor. The frost around the screen goes away again; before, it stayed.
- Animals and monsters are hurt by lava, fire, water, walls, cold and falls like players, with the exceptions of the official server: chickens fall softly, and zombies and skeletons do not drown. They keep clear of such places on their own. Animals that die burning leave cooked meat, and zombies and skeletons burn on for a while after they reach the shade.
- Animals, monsters and items that fall out of the world die or vanish there. Before, animals and monsters fell forever and items lay on the bottom edge.
- Animals and monsters stand on slabs, stairs, campfires and other low blocks at their real height, step up without a jump, do not jump over fences, and fall faster the longer they fall. Before, every block was a full one to them.
- Water, cobwebs, berry bushes, powder snow, ladders and vines end a fall, hay, honey, beds and slime soften it, and the tip of a dripstone makes it worse, as on the official server. Fall damage is rounded down, so 3.5 blocks no longer hurt.

## 0.3.0 for Minecraft Java 26.3 (22 December 2026)

Survival: mobs and fighting, tools and hunger, water and lava, and blocks that connect, fall and drop as on the official server.

Stop a server of version 0.2 with `stop` before updating it. Version 0.2 cannot open the journal of this one.

- Torches, ladders, rails, signs, doors, carpets, lanterns, flowers, crops and other
  attached blocks fall and drop when what holds them is gone, as on the official server,
  and cannot be placed where they could not stay. When the clicked side cannot hold them,
  they take another one. Vines, cactus, sugar cane, bamboo and a few other plants still
  stay.
- Snow that loses its ground or is washed away no longer drops snowballs.
- Doors placed against the side of a block get the same hinge as on the official server.
- Fences, walls, glass panes, bars, fence gates and stairs take the shape that their
  neighbours give them, as on the official server. Leaves placed by players stay.
- Monsters that players leave behind go away as on the official server: at once beyond 128 blocks, and by chance after 30 seconds with nobody within 32. One with `PersistenceRequired` stays.
- Lava, fire, campfires, magma blocks and cactus hurt, players drown under water and suffocate inside blocks, with the timing of the official server. Armor helps where it does there, water puts out a burning player, and air and fire are saved.
- Falling, the void and starving now show the hurt effect, and a second hit within half a second counts only by what it adds.
- A saved chunk is read from its file once. What its chests and furnaces hold comes with it from the chunk workers, so the game no longer opens the file again during a tick.
- Animals and monsters are kept in the entity files of the world, in the official format. The herds of a world from the official server appear, those of RustMC are there when it opens the world, and a crash no longer loses them. Tags RustMC does not use, such as names, are kept. Animals in `animals.json` move over at the first start, and that file becomes `animals.json.old`.
- Animals and monsters rest while no player has their chunk in view.
- Walls shield players from explosions, as much as the shape of their blocks does on the official server. Explosions now also hurt and push animals and monsters and destroy items and experience on the ground; nether stars withstand them. Zombies have their two points of armor.
- Two chests placed next to each other become a double chest, and the half that stays is a chest of its own when the other breaks. Copper chests join too, whatever their age, and take the look of the younger one, as on the official server.
- Creeper explosions break blocks by their blast resistance, measured for every block, and what they break drops as on the official server. What a chest or furnace holds falls out; before, it was gone. Doors, beds and tall plants lose both halves.
- You can write on signs. Placing or using a sign opens the editor on the side you stand at, dyes, glow ink, ink sacs and honeycomb work, and the text is saved in the format of the official server and survives a crash.
- Chunks list their chests, signs, heads, banners and other block entities as on the official server, so they are there for players who join later. Signs, and what banners, heads, spawners, campfires, pots and shelves of a saved world hold, are shown as on the official server. Those that players place in RustMC keep no pattern or food yet.
- The server starts again after something was built in a chunk whose file is damaged. Before, one block there was enough to stop it.
- Items on the ground stay there after a restart and after a crash, in the entity files of the official server. Before, they were gone. They do not grow older while nobody is near.
- Items from another version or a modded server that RustMC cannot read are no longer lost. Nothing can be put into their slots, and a chest, barrel or furnace that holds one does not break; the player is told why.
- After a crash, blocks, chests, furnaces and inventories are as they were at the end of the last tick, all together. Before, a placed block could stay while its item was back in the inventory, and a stack on the cursor or in a crafting grid was lost.
- What waits in the journal of a server of version 0.2 is taken over at the first start. An older version cannot read the new journal, so stop the server normally before going back.
- Documentation: the sources are split into one page per topic, and the README, guides and status pages describe the server as it is now.
- Removed the last code of the early terrain that was not vanilla, with the old item and physics code nothing used. Tests stand on a small flat world.
- Falling blocks come to rest on every block at the height of the official server, measured for all 35,723 block states. Before, flower pots, heads, lanterns, cactus and others were wrong.
- The server does not start when the official block tags are missing, instead of guessing which blocks water washes away.
- Other players sneak, swing their arm, hold their items, wear their armor and show their skin layers and main hand, with the packets of the official server.
- Slabs, stairs, farmland, dirt paths and snow layers block light as on the official server.
- Added the whitelist and player bans: `whitelist.json`, `banned-players.json`, `white-list` and `enforce-whitelist`, and the commands `whitelist`, `ban`, `pardon` and `banlist`, in the formats of the official server.
- `ban`, `whitelist add` and `op` work in online mode for players who are not online: their account is looked up at Mojang without holding up the game. `op` used to accept only players who were online.
- Changing one setting in `server.properties` keeps every other byte, and values may go on in the next line as in Java.
- Removed the early read-only terrain preview: `--run` with a `[listener]` table (the loopback discovery listener and its Java preview session), the `prepare_preview_cache` tool and the packet cache. `--run` now always starts the server and needs a `[server]` table; an old `[listener]` table is refused with a clear message.
- Renamed the tool `prepare_preview_registry` to `prepare_registry_manifest`, which is what it makes.
- Removed `log_level` from `server.toml`: it was required but never had an effect. A file that still has it works and prints a notice.
- An error before the port opens now exits with `4`, as documented, and a busy port is named in the message.
- Removed world code that only the preview used, the `uuid` dependency and the `measure_startup` tool, which timed the preview.
- Rewrote the architecture, compatibility and testing pages for the server as it is now.

## 0.2.1 for Minecraft Java 26.3 (19 December 2026)

RustMC is server software like Paper and Folia: vanilla gameplay, faster. This release removes three things that were only made for local testing.

- Removed `/speed`: it was a tool for local testing, not a vanilla command.
- Removed the `terrain` setting and the simple hill generator: new worlds are always the vanilla Overworld. A `server.toml` that still sets `terrain` gets a clear error asking to delete the line.
- Removed the `load_test` bots from `rustmc-tools`; they were a local benchmarking tool.
- Worlds made with the old `terrain = "simple"` setting should be started fresh (a new `world_dir`): new chunks are vanilla and would not match the old ones.

## 0.2.0 for Minecraft Java 26.3 (18 December 2026)

Blocks you can use: crafting, chests and furnaces, and blocks placed the way you face.

- Blocks are placed the way you face and click: logs, stairs, slabs, trapdoors, buttons, signs, torches on walls and the rest. Doors, beds and tall plants get both halves, and breaking one removes the other. Grass and similar plants are replaced.
- Doors, trapdoors and fence gates open and close, levers switch, and buttons press and release, with the sounds of the official server. Sneaking with something in the hand places it instead.
- Furnaces, smokers and blast furnaces smelt official 26.3 recipes with burn times and speeds read from the official data for all 347 fuels (2x speed in smokers and blast furnaces), keep running while nobody looks, update their `lit` state, drop contents when broken, and save in official 26.3 chunk `block_entities` (experience awards come later).
- Chests (single, double when states carry `type=left`/`right`, trapped, and copper) and barrels open, sync across multiple players, animate lids via Block Event, stay closed under solid blocks, drop contents when broken, survive crashes via a container journal, and save/load in official 26.3 chunk `block_entities` (preserving unread items).
- Crafting works in the 2x2 grid of the inventory and at a 3x3 crafting table, including the recipe book (`Place Recipe` and ghost outlines) and returning items on close, death, leave, breaking the table, or walking out of range.
- Items on the ground show their enchantments, names and other components, and items thrown from the creative inventory appear.

## 0.1.0 for Minecraft Java 26.3 (16 December 2026)

The first version people can download and play on.

- One command starts a server, as with the official one: `./rustmc-server nogui`. The first start writes `eula.txt` and `server.properties` and prepares what it needs from the official server, which it downloads from Mojang. See [docs/QUICK_START.md](docs/QUICK_START.md).
- Added an egg for Pterodactyl, not tried in a panel yet.
- Added `terrain = "vanilla"`: the 26.3 Overworld with biomes, caves, ores, trees, plants and light, generated by a new chunk engine from operator-provided official data. Structures are not generated.
- Fixed real 26.3 clients being disconnected after joining: the teleport confirmation is accepted in the form they send.
- Fixed clients staying on the loading screen after a respawn.
- Fixed blocks not breaking in Survival with the official client, which numbers "finished digging" differently than documented.
- Fixed falls without damage when the client reports the landing without a position.
- Players keep their inventory, armor, off hand, selected slot, health and food when they leave, in the official player file format. Items RustMC cannot read yet stay in the file unchanged.
- Items can be moved in the inventory window, thrown, swapped with the off hand and worn. 1,837 random clicks gave the same result as on the official server.
- Items from the creative menu no longer stack beyond their stack size.
- New players appear on grass near the origin, and chunks changed by players are lit again before they are sent.
- Commands are suggested and coloured while typing; before, the client showed every command in red.
- Documentation: a short README, a page on where RustMC is now, an index of all pages, a contributor guide and a code of conduct. Older plans moved to `docs/history`.
- Added `/version` (or `/ver`) with the build, game version, uptime, tick speed and world at a glance, and the name RustMC in bold red on the debug screen (F3).
- Added `/speed <multiplier> [<target>]` (0.1 to 20) for walking and flying, RustMC's own command; changing game mode in the air no longer stops a creative player flying.
- The whole view is requested at once and chunk packets are compressed at the fast zlib level, so a view distance of 12 loads in about 0.6 s over loopback on the test laptop.
- Fixed saved files becoming unreadable when they hold an empty list, as most player files and many chunks of the official server do.
- Fixed names and signs with emoji being treated as damaged data.

## Before 0.1.0: preview runtime hardening

- Fixed the preview chunk cache serving packets built by an older generator: its key now includes a build-time fingerprint of the generator and encoder sources.
- Preview play sessions now use `preview_session_lifetime_ms` (default 600 s, as before) and a per-second read budget, `preview_read_bytes_per_second`, instead of fixed 600 s / 1 MiB caps that closed long sessions.
- Cache writes no longer hold the cache lock during file I/O and fsync, so disk latency cannot stall the network loop.
- Chunk workers can now be handed several requests per poll, and a worker that cannot load its inputs logs why.
- The preview no longer disconnects a client that middle-clicks a block or entity or closes its inventory.
- A login attempt on a discovery-only server or with the wrong protocol now receives a login disconnect with a reason instead of a silent close.
- Java packet IDs now come from one module checked against the official 26.3 packet report; `preview_seed` accepts the full signed 64-bit range.
- CI builds rustdoc with warnings denied.

## Before 0.1.0: opt-in Overworld terrain probe

- Added bounded parallel generation of operator-provisioned Java 26.3 Overworld chunks behind an explicit loopback preview setting. The original terrain preview remains the default.
- Added a local, size-bounded immutable chunk packet cache and a spawn prewarmer; it does not save block edits or player state.
- Reduced measured cold generation cost on a pinned four-chunk sweep by about 10.6% through equivalent noise arithmetic, and combined completed chunks into bounded acknowledged batches. Exact vanilla parity and full-client loading speed remain unverified.
- Added bounded X/Z memoization for horizontal shift noise during cold vanilla-preview generation; a local 4×4-chunk sweep improved, with nine encoded packets unchanged. Feature-stage generation and client-visible speed remain open.
- Corrected the read-only region oracle's chunk-length handling for unpadded Java 26.3 save files and recorded a seed-2027 comparison sample.
- Prefer the forward edge within square chunk shells during movement and let stationary players use the configured worker pool for outer cold chunks, while keeping the same bounded maximum.
- Use `rustc-hash` for bounded coordinate caches in the Overworld generator. A ten-run, cold four-chunk seed-2027 sample improved from a 1.134 s median to 1.062 s; packet bytes matched the prior build for 49 seed-2027 and nine seed-2026 chunks. Client loading speed remains unmeasured.
- Fill the three-chunk square around the player before sending farther chunks in the Java preview, preventing early far results from appearing beside nearby gaps. Cold chunks can still take time to generate.

## Before 0.1.0: Milestone 2 discovery

- Added bounded Java 26.3 status/ping and Bedrock 1.26.51 UDP discovery paths with independent codec and process tests. Java server-list status was observed in a matching client; Bedrock real-client evidence remains open. Login and world remain absent.
- Added an independent, deterministic seeded terrain prototype and raw generation-only measurement utility. It is not yet sent to a client.
- Added an opt-in, loopback-only Java login and known-pack exchange experiment for 26.3. A matching client acknowledged the known pack, then timed out awaiting registry data. It is unauthenticated and stops before complete configuration/play; no playable world exists.

## Milestone 1

- Added a bounded loopback-only development listener, strict runtime configuration, lifecycle events, signal shutdown, and process integration tests.
- Added raw startup measurement tooling and a locked dependency-license CI gate. No playable world exists.

## Milestone 0 foundation

- Drafted independent architecture, compatibility boundaries, decisions, and contributor policies.
- Added one-package Rust bootstrap CLI with configuration validation, tests, and CI configuration.

No playable server or release exists.
