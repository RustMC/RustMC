# Commands

The commands the server accepts, typed by players with `/` or at the server
console with or without it.

## The playable server

The playable server ([SERVER.md](SERVER.md)) runs its own commands against the
shared world. Players have their level from `ops.json` (0 if they are not an
operator); the console has level 4. Levels follow the vanilla command pages
on minecraft.wiki.

| Command | Level | Arguments | Effect |
| --- | --- | --- | --- |
| `help` | 0 | none | Lists the commands the sender may use |
| `version`, `ver` | 0 | none | RustMC's version and commit, the Minecraft version, how long the server has run, its tick speed, and players and chunks loaded |
| `list` | 0 | none | Players online and the limit |
| `say` | 2 | a message | Shows the message as `[sender] message` to everyone |
| `gamemode` | 2 | a mode (name, abbreviation or 0 to 3), optionally a target | Changes the game mode; abilities and the tab list follow |
| `tp`, `teleport` | 2 | a location or a player, optionally targets first; with targets, after the location also a rotation, `facing <location>` or `facing entity <player> [eyes\|feet]` | Teleports; `~` is relative to the sender, `^` is refused, the console needs absolute coordinates |
| `give` | 2 | targets, an item and optionally a count (1 to 6,400) | Adds stacks of the item's vanilla stack size; what does not fit is reported, not dropped |
| `time` | 2 | `set` (ticks, `d`/`s`/`t` units, or `day`, `noon`, `night`, `midnight`), `add`, `query daytime`/`gametime`/`day` | Changes or reports the day clock; every client is updated |
| `difficulty` | 2 | optionally `peaceful`, `easy`, `normal` or `hard` | Reports or changes the world difficulty |
| `summon` | 2 | an entity (cow, pig, sheep, chicken, zombie, skeleton, spider, creeper) and optionally a position | Spawns the entity |
| `kick` | 3 | a target and optionally a reason | Disconnects the player |
| `ban` | 3 | a player name and optionally a reason | Adds the player to `banned-players.json` and disconnects them if online |
| `pardon` | 3 | a player name | Removes the player's ban |
| `ban-ip` | 3 | an IP address, or a player who is online, and optionally a reason | Adds the address to `banned-ips.json` and disconnects everybody who plays from it |
| `pardon-ip` | 3 | an IP address | Removes the ban of the address |
| `banlist` | 3 | optionally `players` or `ips` | Lists the bans |
| `whitelist` | 3 | `on`, `off`, `list`, `reload`, or `add`/`remove` with a player name | Manages `whitelist.json`; with `enforce-whitelist`, turning it on or reloading disconnects players not on it (operators stay) |
| `op`, `deop` | 3 | a player name | Grants or removes operator level 4 and saves `ops.json` |
| `stop` | 4 | none | Saves and shuts the server down |

Selectors: `@a`, `@s`, `@p`, `@r` and player names; selector arguments such
as `@a[distance=..5]` are not supported yet. The client is told which commands
the player may use, so it suggests and colours them while they are typed.

`ban`, `pardon`, `whitelist add`, `whitelist remove`, `op` and `deop` also work
for players who are not online. In online mode the server then asks Mojang whose
name it is, unless the player has joined since the start or is on the list; the
reply comes when Mojang answers, and the game goes on meanwhile. If Mojang
cannot be reached, nothing changes and the reply says so.

`whitelist on` and `off` are saved in `server.properties`. A server started with
a TOML file keeps them only until it stops, and the reply names the setting to
change.

An address ban stops everybody behind that address, such as a family or a
school, and many people get a new address now and then. If players reach the
server through a proxy or tunnel, they all share its address: do not ban it.
Operators are not spared, so banning your own address locks you out; the server
console can lift it with `pardon-ip`.

