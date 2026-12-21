# Visible players

Part of the [sources](../PROVENANCE.md) of RustMC.

## Visible players: sneak, swing, equipment and skin layers (17 December 2026)

Onlooker packets for remote player appearance were captured live on the official
26.3 server:

- **Wire formats measured on official 26.3.**
  - `Set Entity Data` (clientbound `101`): index `0` Byte (`0x02` crouching),
    index `6` Pose serializer `20` (`0x14`: `0` Standing, `5` Crouching),
    index `9` Float serializer `3` (health), index `15` (`0x0f`) HumanoidArm
    serializer `42` (`0x2a`: `0` Left, `1` Right), and index `16` (`0x10`)
    Byte (the displayed skin parts, as the client sent them).
  - `Swing Animation` (clientbound `123`): `entity_id: VarInt`,
    `hand: VarInt` (`0` main hand, `1` offhand), `type: VarInt`,
    `duration: VarInt`. Sent to viewers on `serverbound::PUNCH` (`46`,
    0-byte payload) and `Use Item On` block use/placement.
  - `Set Equipment` (clientbound `104`): `entity_id: VarInt`, followed by
    `(slot_id | 0x80_if_more, Slot)` for slots `0` (main hand), `1` (offhand),
    `2` (feet), `3` (legs), `4` (chest), and `5` (head). On spawn only
    non-empty slots are sent; on `SwapItemInHand`, `Entity Event 55` (`0x37`)
    swaps hands visually on viewers without resending `Set Equipment`.
- **Second measurement on official 26.3 (19 and 22 December 2026)**, two or more
  scripted offline-mode clients on a flat world, every clientbound packet logged:
  - Entity data goes to the player and to its viewers, with only the changed
    entries. At join and when a player comes into view, every entry that
    differs from its default: health `20.0` and skin parts `0x7f` give
    `09 03 41a00000 10 00 7f ff`; a client that never sent `Client Information`
    gives the health entry alone.
  - Sneaking sends the flag, then the pose one tick (50 ms) later. While
    flying only the flag is sent; the pose follows when the player lands.
  - After a respawn the player gets all of its own entries again (health
    `20.0`, left arm, skin parts `0x35`) without the sneaking flag it died
    with. Viewers get `remove_entities` 20 ticks after the death and the player
    as new at the respawn; RustMC keeps the player in view instead.
  - `Client Information`: skin parts `0xff` and `0x80` come back unchanged;
    main hands `2` and `-1` become left (`0`). One byte too few or too many
    disconnects, and so does a `punch` with a body.
  - A punch swings with type `1` for `6` ticks with an empty hand and with
    type `2` for `13` ticks with a wooden spear, whose item report has
    `attack_animation` `stab`, `13`.
  - A successful use (chest, crafting table, furnace, trapdoor, fence gate,
    barrel, oak door, button, also one that is already pressed) or placement
    sends the swing twice at the same moment. An iron door and an empty off hand send none.
- **Live comparison against official 26.3 (17 December).**
  - 10 live checks (two `Client Information` skin/hand updates, sneak on/off,
    `PUNCH` arm swing, equipping all 6 slots, hotbar switch to empty, hand
    swap `Entity Event 55`, late-joining viewer spawn metadata and equipment):
    **10 / 10 matched (0 differences)**.
