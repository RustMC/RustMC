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
| `say` | 2 | a message | Sends `[sender] message` to everyone |
| `gamemode` | 2 | a mode (name, abbreviation or 0 to 3), optionally a target | Changes the game mode; abilities and the tab list follow |
| `tp`, `teleport` | 2 | a location or a player, optionally targets first | Teleports; `~` is relative to the sender, `^` is refused, the console needs absolute coordinates |
| `give` | 2 | targets, an item and optionally a count (1 to 6,400) | Adds stacks of the item's vanilla stack size; what does not fit is reported, not dropped |
| `time` | 2 | `set` (ticks, `d`/`s`/`t` units, or `day`, `noon`, `night`, `midnight`), `add`, `query daytime`/`gametime`/`day` | Changes or reports the day clock; every client is updated |
| `difficulty` | 2 | optionally `peaceful`, `easy`, `normal` or `hard` | Changes or reports the difficulty |
| `summon` | 2 | an entity and optionally a position | Creates an animal or a monster of a kind RustMC has |
| `kick` | 3 | a target and optionally a reason | Disconnects the player |
| `op`, `deop` | 3 | a player name | Grants or removes operator level 4 and saves `ops.json` |
| `stop` | 4 | none | Saves and shuts the server down |

Selectors: `@a`, `@s`, `@p`, `@r` and player names; selector arguments such
as `@a[distance=..5]` are not supported yet. The client is told which commands the player
may use, so it suggests and colours them while they are typed.

