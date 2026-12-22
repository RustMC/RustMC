# Where a new world spawns

How RustMC knows the place, checked against the official 26.3 server on
22 December 2026. The code is `worldgen/spawn.rs`.

## What is published

- minecraft.wiki [World spawn](https://minecraft.wiki/w/World_spawn?oldid=3937361):
  66 points on circles up to 2,048 blocks from the origin, then 862 points on
  16 circles about 32 blocks apart around the best of them; each is judged by
  its climate and its distance to the origin.
- `spawn_target` in the official noise settings: the climates a spawn should
  have. In 26.3 that is land (continentalness from -0.11) without rivers
  (ridges outside -0.16 to 0.16).

Points that lie one circle distance apart along each circle give exactly 66 and
862.

## What was measured

27 worlds with different seeds were made by the official server and their
`spawn.pos` read from `level.dat`:

- The spawn is the north-west corner of a chunk in all 27.
- The first point of a circle lies south of the middle, the next to its east.
- Climate decides, and distance only between equals. In 24 worlds any weight of
  climate from 1,024 up gives the same places. Three seeds where weights
  disagree were looked for among 900 and then made on the official server:
  5155, 5656 and 5787. Only weights from 100,000 up fit all three, and among
  the 900 none of those differs from climate alone.

## The block in the chunk

The server was started on a new world for each of the 27 seeds and the spawn it
saved compared with the official one, height included:

- 24 of 27 are the same block.
- 3 differ in height only (seeds 5, 12345 and -5555555555). The official spawn
  is on top of a tree in all three. Some trees of RustMC differ from the
  official ones (issue #176), which is the likely cause; the trees at these
  three places were not compared block by block.
- All 27 are the same after a restart.

In all 27 the corner of the chunk itself had dry ground, so the order in which
other chunks and columns are looked at is not checked against the official
server.

## Where players appear

Measured by letting test players join the official server, whose spawn was moved
with `setworldspawn`:

- 228 new players in survival stood on 182 different blocks of the 21 by 21
  around the spawn, about as many as chance gives (178). Creative and spectator
  players are spread too, and so are players who died (14 of 14 elsewhere).
- Every column of the square is tried: a single stone in the open sea got all 8
  players who joined.
- In a column the highest block counts that does not let a player through. It
  has to have a full top and no water in it, else the column is not used. Tried
  one by one: slabs, fences, carpets, soul sand, mud, farmland, dirt paths and
  more than one layer of snow are not used; leaves, glass, ice, upper slabs and
  scaffolding are; grass, signs, torches, cobwebs, rails, powder snow and one
  layer of snow are passed through.
- Without any such column players stand at the spawn itself, on top of what is
  there, water included. The height of the spawn makes no difference.
- In adventure mode everybody appears at the spawn itself.

Different on purpose or not the same:

- 12 of 20 adventure players of the official server appeared at the bottom of
  the world, at height -63, the others on the ground. RustMC puts all of them on
  the ground.
- Beside a river, where 30 of 441 columns could be used, some columns of the
  official server got up to 15 of 130 players. RustMC gives each the same
  chance.
- The game rule `respawn_radius` cannot be changed yet.

200 players joined RustMC on the same seed: the packet for compasses was the
same byte for byte, and of 64 columns used on both servers 48 had the same
height. The others are most likely trees that stand on one of the two only
(issue #176); they were not compared block by block.

## Worlds that exist already

- Two worlds made with the released 0.3.0 keep the place they had, and returning
  players stand where they were.
- A world of the official server uses its own spawn; its `level.dat` is not
  changed.

## Check it

`new_worlds_spawn_where_the_official_server_puts_them` holds the seeds and
chunks. It needs the official data:

```sh
RUSTMC_VANILLA_DATA=<data root> cargo test --release -p rustmc-server --lib \
  official_server_puts_them -- --ignored --nocapture
```
