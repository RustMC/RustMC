# Whitelist and bans

Part of the [sources](../PROVENANCE.md) of RustMC.

## Whitelist and player bans (17 December 2026)

Measured directly on the official Java 26.3 server via server console commands
and raw login probes:

- **File formats.** `whitelist.json` stores `[{"uuid", "name"}]`;
  `banned-players.json` stores `[{"uuid", "name", "created", "source", "expires", "reason"?}]`
  where `"created"` uses `YYYY-MM-DD HH:MM:SS ±HHMM`, `"expires"` is `"forever"`
  for permanent bans, and `"reason"` is omitted when the default reason
  (`Banned by an operator.`) is used.
- **Login disconnects.** `login_disconnect` sends exact translate JSON
  components: `{"translate":"multiplayer.disconnect.not_whitelisted"}` when the
  whitelist is enabled and the player is neither whitelisted nor an operator
  (verified live that operators bypass the whitelist);
  `{"translate":"multiplayer.disconnect.banned.reason","with":[{"translate":"multiplayer.disconnect.banned.reason.default"}]}`
  for default bans and `"with":["<reason>"]` for custom reasons.
- **Commands.** Verified exact replies and level-3 permissions for
  `/whitelist on|off|list|add|remove|reload`, `/ban <player> [<reason>]`
  (kicking online players immediately), `/pardon <player>`, and
  `/banlist [players]`, plus `white-list` and `enforce-whitelist` in
  `server.properties`.
- **Behaviour taken from vanilla's design, not yet compared live.** Entries
  match players by UUID only; `/whitelist on|off` writes `white-list` back to
  `server.properties`; an entry has
  fallbacks (unreadable `created` means now, unreadable `expires` means permanent, a
  missing `source` is `(Unknown)`); a timed ban adds
  `multiplayer.disconnect.banned.expiration` with the end date
  (`yyyy-MM-dd HH:mm:ss z`); an unknown player name is
  `That player does not exist` (`argument.player.unknown`); bans and the
  whitelist are checked again when a player finishes configuration; in-game
  kicks use `multiplayer.disconnect.banned` and
  `multiplayer.disconnect.not_whitelisted`.
- **Players who are away (22 December 2026).** The name lookup of
  minecraft.wiki `Mojang API` was tried against the live service: `GET
  https://api.minecraftservices.com/minecraft/profile/lookup/name/<name>`
  answers `{"id", "name"}` with 200, and 404 for a name nobody has. The words of
  the replies for a failed lookup and an unsaved whitelist switch are RustMC's.

## Address bans (22 December 2026)

Measured on the official Java 26.3 server with its console, a test operator and
test players; the same steps are in `server/tests/access.rs`:

- **File.** `banned-ips.json` holds `{"ip", "created", "source", "expires",
  "reason"?}` like the list of players. Version 6 addresses are written in full
  (`0:0:0:0:0:0:0:5`).
- **Order at login.** Banned name, then whitelist, then banned address.
  Operators pass the whitelist but not an address ban.
- **Messages.** `multiplayer.disconnect.banned_ip.reason` at login, with
  `multiplayer.disconnect.banned_ip.expiration` for a timed ban, and
  `multiplayer.disconnect.ip_banned` for those who are playing. The one who bans
  their own address gets the reply first and is disconnected too.
- **Dates in messages** read `2027-01-05 at 10:00:00 GMT+05:30`; a server in the
  zone UTC writes `UTC`, one in London in winter `GMT`. The bans of players use
  the same form, which corrects what RustMC sent before.
- **Replies** of `ban-ip`, `pardon-ip` and `banlist`, with a valid address, a
  player, nonsense and an address that is or is not banned.

The same 21 steps (commands, joins and a player who is banned while playing) were
then run on both servers: replies, messages at login, the message in the game and
the saved file are the same.

Not the same:

- `ban-ip` and `pardon-ip` also take version 6 addresses; the official commands
  stop at the colon.
- An entry of the file that is not an address is skipped and logged; the
  official server lists it, although it can match nobody.
- `banlist` shows bans in the order they were made; the official order varies.
- Other operators are not told about commands, for no command yet.

## Damaged files (23 December 2026)

The official 26.3 server was started once with each of these files:

| File | Damage | Official server |
| --- | --- | --- |
| `banned-players.json`, `banned-ips.json` | a missing comma | does not start |
| `banned-players.json` | `{}`, or a number between the entries | does not start |
| `banned-players.json`, `banned-ips.json` | an entry without `uuid` or `ip`, or with an impossible one | starts without it, and the entry is lost from the file |
| `banned-players.json` | empty | starts with no bans |
| `whitelist.json` | a missing comma | starts with an empty whitelist |

RustMC does the same, with one difference: before a change replaces a file with
something in it that could not be read, the file is copied to
`<name>.damaged`, then `<name>.damaged-2` and so on. If that fails, the list is not
changed.
