# Movement checks

Measured on 22 December 2026 on the official Java 26.3 server, on a flat world.
Test players sent moves and we noted whether the server took them, sent the
player back, or disconnected them. The cases are repeated in
`server/game/movement/pace.rs` and `server/game/movement/walls/tests.rs`.

## Moves in a tick

- Two changes of position without an end of the client's tick between them
  disconnect the player with `multiplayer.disconnect.invalid_player_movement`.
  Turning as well does not.
- The n-th move since the last server tick is undone if it ends further from
  where that tick began than the root of 100 × n blocks. With more than five
  moves, n is 1. So one move of 10 passes and one of 10.1 does not; two of 6
  pass, three do not; of ten moves of 2 the sixth is undone. This holds in every
  game mode.

## Blocks

- A move is undone if the player would reach into a block they were not in
  before. 0.0000001 of a block passes, 0.00001 does not. Who is inside a block
  already may move on.
- A move is undone if blocks on the way stop it more than a quarter of a block
  short of its end, sideways. The server moves up or down first and lets a player
  step up 0.6. Creative players may pass a wall this way, not end in it;
  spectators may do both.
- How far a move went up or down is not compared: a move through a ceiling to a
  free place passes.
- Stairs, slabs, carpets, ledges, jumps on a block and cobwebs pass at every
  speed tried.

## Hovering

- A player who for 80 ticks does not sink, or sinks 0.03 a move, is disconnected
  with `multiplayer.disconnect.flying`; one who sinks 0.05 is not.
- Creative players, and players on a ladder, in water, beside a block or with
  levitation are not. Slow falling is no excuse.

## Comparison

RustMC opened the world of the official server and got the same 112 cases. All
came out the same but hovering with levitation, which RustMC does not have. Moves
that are sent in one go can fall into two server ticks; then both servers accept
some they would undo otherwise.

The real 26.3 client then played a course on RustMC: it walked, sprinted, jumped,
swam, crawled, climbed and sneaked past stairs, slabs, doors, fences, walls,
panes, bars, water, ice, slime and ladders, and through a field of random blocks
for a minute. No move on the course was undone. One was undone after a teleport
to a place that was not generated yet: the client falls for one tick there, and
was put back where it should be.

## Not the same

- Only blocks whose shape is known exactly stop a player: whole blocks, stairs,
  slabs, fences, walls, panes, bars, gates, doors and trapdoors. Chests, beds,
  pots and other blocks with a shape of their own are open for now, so that
  nobody is sent back by mistake.
- The server takes the smaller body where the client may have changed it
  already, and a swimming one in water.
- There is no levitation in RustMC yet, and no `allow-flight` setting.
