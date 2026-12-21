# Hunger, eating and experience

Part of the [sources](../PROVENANCE.md) of RustMC.

## Survival hunger, healing and starving (17 December 2026)

Hunger, saturation, exhaustion, natural healing, starving by difficulty,
sprinting, and `player.dat` persistence were measured live on the official 26.3
server:

- **Protocol and numeric rules measured on official 26.3.**
  - `serverbound::PLAYER_COMMAND` (packet `42`) toggles sprinting with action
    `1` (`START_SPRINTING`) and `2` (`STOP_SPRINTING`).
  - `clientbound::CHANGE_DIFFICULTY` (packet `10`) carries `[difficulty_id,
    locked]` (`0` Peaceful, `1` Easy, `2` Normal, `3` Hard).
  - Exhaustion rates: walking on ground `0.0`; sprinting on ground
    `0.1 * round(horizontal_m * 100) * 0.01`; moving in water
    `0.01 * round(dist_m * 100) * 0.01`; normal jump `0.05` and sprint-jump
    `0.20` (on `prev_on_ground && !on_ground && dy > 0`, with no horizontal
    sprint cost while airborne); breaking any block in Survival `0.005`
    (including zero-hardness blocks); fall damage `0.0`.
  - Per-tick drain: when `exhaustion > 4.0`, subtract `4.0` once per tick and
    decrement `saturation` by `1.0` (floored at `0.0`), else decrement `food`
    by `1` unless Peaceful.
  - Natural healing: fast heal (`food == 20 && saturation > 0.0`) every 10
    ticks adds `min(saturation, 6.0) / 6.0` HP and `min(saturation, 6.0)`
    exhaustion; slow heal (`food >= 18`) every 80 ticks adds `1.0` HP and
    `6.0` exhaustion.
  - Starving (`food == 0`): every 80 ticks deals `1.0` damage down to `10.0`
    HP on Easy, `1.0` HP on Normal, `0.0` (`death.attack.starve`) on Hard,
    and never on Peaceful.
  - Peaceful passive recovery: `+1.0` health every 20 ticks, `+1` food every
    10 ticks, `+1.0` saturation (up to `food`) every 20 ticks.
  - `Set Health` is sent only when health, food, or `(saturation == 0.0)`
    changes since the last packet.
- **Live comparisons against official 26.3.**
  - 5-minute (6,000-tick, 300 checkpoints every 20 ticks) identical movement
    sequence at 20 TPS covering walking, fall damage, fast healing, ground
    sprinting, slow healing, 120 real 12-tick sprint-jump arcs, `food <= 6`
    sprint cutoff, 100 real 12-tick normal jump arcs, and Peaceful recovery:
    **293 / 300 checkpoints matched identically** (all 270 non-Peaceful
    checkpoints 270/270 identical, 0 differences; the 7 transient Peaceful
    checkpoints differed by one 0.5 s `tick_count % 20` phase step with
    identical `+1.0 HP / +2 food / +1.0 sat` per 20 ticks, converging back to
    exact `(20.0, 20, 7.0)` for all remaining 23 checkpoints).
  - Starving & `player.dat` interoperability: Official 26.3's saved
    `players/data/<uuid>.dat` (`hp=12.0, food=0, sat=0.0`) loaded identically
    on RustMC; Easy stopped at `10.0`, Normal stopped at `1.0`, Hard starved
    to death (`0.0`) and respawned to `(20.0, 20, 5.0)` with **0 differences**.

## Eating and drinking (17 December 2026)

Eating and drinking wire packets, durations, food/saturation restoration,
remainders, cancellation, and Creative behavior were measured live on the
official 26.3 server:

- **Wire protocol and rules measured on official 26.3.**
  - Only items carrying `minecraft:consumable` can be eaten or drunk by
    players (fish buckets carry `minecraft:food` without
    `minecraft:consumable` and cannot be eaten).
  - Starting consumption sends `Set Entity Data` (packet `101`), LivingEntity
    index `8` (Byte): `0x01` (main hand) or `0x03` (offhand) to both actor
    and viewers; stopping or finishing clears bit `0` (`0x00` main hand,
    `0x02` offhand).
  - Duration is `round(consume_seconds * 20)` ticks (`32` standard foods, `16`
    `dried_kelp`, `40` `honey_bottle`). Onlookers hear `consumable.sound`
    every 4 ticks starting at elapsed tick 8.
  - Completion sends `Entity Event 9` (`FinishUsingItem`) to the actor,
    updates `food = min(20, food + nutrition)` and
    `saturation = min(food, saturation + food.saturation)`, plays
    `consumable.sound` and (for foods) `minecraft:entity.player.burp` (sound
    source `7`), clears hand-active metadata, and in Survival/Adventure
    consumes 1 item while placing `minecraft:use_remainder` (`bowl`,
    `glass_bottle`, `bucket`) in-place when count hits 0 or granting it to
    the inventory when items remain. Creative players may eat at full hunger
    without consuming the item or creating a remainder.
  - Cancellation on `Player Action` status `6` (`ShootArrowOrFinishEating`),
    hotbar slot switch, drop/swap, slot mutation, death, or disconnect clears
    hand-active metadata immediately.
- **Live comparison against official 26.3.**
  - All 47 26.3 items carrying `minecraft:food` or `minecraft:consumable`
    (40 edible foods, 3 non-food drinks `milk_bucket`/`ominous_bottle`/`potion`,
    and 4 non-edible fish buckets) compared live over TCP at 20 TPS from a
    shared `food=6, saturation=0.0` `player.dat`: **47 / 47 matched (0
    differences)** on consume eligibility, duration (ticks), resulting
    `(food, saturation)`, and remainder item.
  - Status-effect / teleport `on_consume_effects` (out of scope until status
    effects exist) are documented in `server/game/eating.rs`: `chicken`,
    `chorus_fruit`, `enchanted_golden_apple`, `golden_apple`, `honey_bottle`,
    `milk_bucket`, `ominous_bottle`, `poisonous_potato`, `pufferfish`,
    `rotten_flesh`, `spider_eye`, `suspicious_stew`, and `potion`.

## Experience orbs and `Set Experience` (17 December 2026)

Measured live on the official Java 26.3 server alongside `reports/registries.json`:

- **Experience orb entity.** `minecraft:experience_orb` has entity type ID `50`.
  `set_entity_data` encodes index `8` (`DATA_VALUE`, serializer `1` VarInt) as
  `08 01 <value:VarInt> ff`.
- **`Set Experience` (`105`).** Wire layout is `progress: f32` (`0.0..1.0`),
  `level: VarInt`, `total_experience: VarInt`. Measured live after picking up
  5 XP from level 0: `3f36db6e 00 05` (`5.0 / 7.0`, level `0`, total `5`).
- **Sounds.** `minecraft:entity.experience_orb.pickup` (`622`) and
  `minecraft:entity.player.levelup` (`1321`) verified from `reports/registries.json`.
