# Block support

What holds attached blocks on the official Java 26.3 server, what falls when
it is gone, and how it was found out (22 December 2026).

## How it was measured

On a fresh flat world of the official server, each attached block was set in
place first and the block that should hold it second, so that its arrival made
the server check the attached block again. The world was then saved and read
back. Random ticks and block drops were off.

| Run | Attached blocks | Holding blocks |
| --- | --- | --- |
| Shapes | 27 kinds: torch, lantern, rail, snow and others on the floor or ceiling; wall torch, ladder, button and wall sign in four directions | 4,304 states: every block, and each of its properties changed one at a time |
| Combined shapes | the same 27 kinds | 445 states of 23 kinds of part block with all their properties combined |
| Needs | 64 kinds of attached block and plant | the default state of 1,286 blocks |

## What it showed

A block offers up to four things to what is fixed to it:

| Hold | Needed by | Given by |
| --- | --- | --- |
| A whole face | buttons, levers, ladders, wall torches, tripwire hooks, doors, redstone dust | full blocks; the back of stairs, the flat side of slabs, closed trapdoors and doors; the back of an extended piston |
| The middle of the top or bottom | torches, lanterns, pressure plates | also fences, panes, bars, chains, anvils, and walls that have a post or an arm |
| The rim of the top | rails, repeaters, comparators, pressure plates | also hoppers, composters and cauldrons |
| Being solid | signs and banners | everything but air, fluids, plants and small attached things |

- Leaves hold signs and snow, but nothing that needs a face.
- Redstone dust lies on hoppers too.
- Carpets lie on anything but air. Snow follows the official tags
  `cannot_support_snow_layer` and `support_override_snow_layer`.
- Plants stand on what their official tag names, such as
  `supports_vegetation`, `supports_crops` or `supports_nether_wart`.
- The upper half of a door or a tall plant needs its lower half.

The rules in `server/placement/surfaces.rs` and `support.rs` were compared with
all of these. The answers that differ belong to blocks that did not stay as
they were set, so they say nothing about the rule: dripstone and spikes that
fell, extended pistons that drew back, frosted ice that melted, and dirt paths
that turned to dirt under a block. Air as the second block gives no update, so
it was left out.

## Which side is taken

A torch, sign, banner, lever, button, ladder or lantern that the clicked block
cannot hold looks for another block around its cell. This was read from
clicks sent to both servers with the same view:

- The clicked side comes first, then the others in the order the player looks.
- What has a form of its own for walls (torches, signs, banners) tries all four
  walls once it comes to one. After a click on a side the floor therefore comes
  last, even for a player who looks down; after a click on a ceiling it comes
  first for them.
- The official server turns the head of a player one tick after their packet
  says so. A test that turns and clicks at once measures the view before.

## What drops

A fallen block drops what its loot table says, with no tool and nobody who
broke it. That matters for snow, whose table asks for somebody: a layer that
loses its ground drops nothing.

## Side by side with RustMC

The same clicks went to both servers, each run on a fresh world.

| Run | Checks | Differ |
| --- | --- | --- |
| Random placing and breaking of 26 kinds of block in a box of 5 × 3 × 5, every cell compared after each step | 1,512 | 2 |
| Side taken by torch, sign, banner, lever and ladder: 5 directions × 5 heights of view, clicked from the side and from below | 250 | 0 |
| Hinge of a door clicked against each side of a hopper: 4 sides × 4 directions of view × 2 places on the side | 32 | 0 |
| Items dropped when the holding block or one half of a plant or door is broken | 51 | 0 |

The two that differ are signals: a pressure plate with an item on it powers the
repeater or hopper beside it, and RustMC has no redstone yet.

## Not covered

- Vines and other growths on several faces, hanging plants, dripstone, chorus,
  scaffolding, mushrooms, sugar cane, cactus, bamboo and water plants stay in
  place for now. They need their own rules.
- Candles were seen to stay in the air and are left alone.
- Bells were not measured.
