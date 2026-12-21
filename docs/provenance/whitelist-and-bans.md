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
  `server.properties`; a malformed file or entry is logged and skipped
  (unreadable `created` means now, unreadable `expires` means permanent, a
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
