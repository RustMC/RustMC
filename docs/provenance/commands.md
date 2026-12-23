# Commands

Where the rules of single commands come from. The overview of all sources is
[PROVENANCE.md](../PROVENANCE.md).

## Teleporting with a direction (23 December 2026)

33 `/tp` commands from the console and from a player with operator rights were run on
the official Java 26.3 server, and the packets to the moved player were read.

- A whole number for x or z means the middle of the block: `10 -50 10` arrives at
  `10.5 -50 10.5`. y is taken as it is.
- A rotation or `facing` is accepted only when the moved players are named before the
  place. `tp 1 2 3 4 5` is an error.
- Without a rotation, Player Position has yaw and pitch marked as relative (flags `8`
  and `16`) with the value 0, so the client keeps its view.
- An absolute angle is sent as it is, with yaw brought into -180 to 180 (`270` becomes
  `-90`) and pitch unchanged (`95` stays `95`; the client limits it). An angle with `~`
  is sent as relative, as the difference to the view of the moved player. `~200` is
  sent as `-160`.
- `facing` sends Player Position as without a rotation, then Player Look At from the
  feet of the player to the place, or to the entity. For an entity, the feet are
  the default and `eyes` is 1.62 blocks higher.
- `~` in the place to face counts from where the sender was before the teleport.
- `^` is no rotation, and `NaN` is refused.

RustMC sends the same packets, except that it always sends x, y and z as absolute.
Only players can be teleported and faced so far.
