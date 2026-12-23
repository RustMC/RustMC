# Independent development and provenance

RustMC core design and code are developed independently. Do not copy competing server implementations or architecture as a template, use decompiled proprietary code, or redistribute unapproved game assets. Primary technical documentation and reviewed general-purpose libraries are allowed. This is a process policy, not proof that every concept is unprecedented. Contributions must identify source, usage, license, and fixture/data origin; do not invent cryptography. One scoped exception exists: [ADR-0014 as amended](decisions/ADR-0014.md) lets terrain work **read** deobfuscated vanilla or PaperMC generation code for understanding only; nothing consulted may enter git in any form, and each session is logged below.

| Item | Origin | Use and review |
| --- | --- | --- |
| RustMC architecture and M0 scaffold | Project requirements and independent design | Proposed; owner review pending |
| Rust toolchain/Cargo | Rust project documentation | Build behavior; toolchain pinned |
| `toml` crate and transitive dependencies | crates.io packages in `Cargo.lock` | Configuration parsing; locked license metadata reviewed below; advisory review pending |
| `rustc-hash` 2.1.4 | [crate source](https://crates.io/crates/rustc-hash/2.1.4) | Faster hashing of internal, bounded world-coordinate caches only. Declares `Apache-2.0 OR MIT`; no protocol, identity, or unbounded user-input map uses it. |
| `crc32fast` 1.5.6 | [crate source](https://crates.io/crates/crc32fast/1.5.6) | CRC-32 integrity checks for the world journal and checkpoint files; detects torn writes and bit damage, with no security use. Declares `MIT OR Apache-2.0`; already locked as a transitive dependency. |
| `rsa` 0.10.0, `aes` 0.9.4, `cfb8` 0.9.1, `sha1` 0.11.0, `getrandom` 0.4.4 (RustCrypto) | [crates.io](https://crates.io/crates/rsa/0.10.0) | Online-mode protocol encryption (`net::crypto`) and the signatures of chat (`net::chat_keys`, RSA with SHA-1 and SHA-256): the 1024-bit server key, PKCS#1 v1.5 decryption of the shared secret, AES-128/CFB8 stream ciphers and the SHA-1 session hash, as minecraft.wiki `Java Edition protocol/Encryption` specifies. `rsa` 0.10 uses constant-time `crypto-bigint` arithmetic. All declare `MIT OR Apache-2.0`; their transitive RustCrypto support crates are listed in the license gate. No cipher is implemented in RustMC. |
| `base64` 0.23.1 | [crates.io](https://crates.io/crates/base64/0.23.1) | Reads the public keys of the account service (`net::chat_keys`). `ureq` already used it. `MIT OR Apache-2.0`. |
| `ureq` 3.5.2 with `rustls` 0.23, `ring` 0.17 and `webpki-roots` 1.0 | [crates.io](https://crates.io/crates/ureq/3.5.2) | HTTPS client for the account service (`net::session_server`): the online-mode check, names and the keys for signed chat, with a 10 s timeout and a bounded response size. Licenses: `ureq` `MIT OR Apache-2.0`; `rustls` `Apache-2.0 OR ISC OR MIT`; `ring` `Apache-2.0 AND ISC`; `rustls-webpki` and `untrusted` `ISC`; `subtle` `BSD-3-Clause`; `webpki-roots` `CDLA-Permissive-2.0` (the Mozilla root certificate list as data). All are compatible with Apache-2.0; a binary release must carry their notices. |
| `tikv-jemallocator` 0.8.0 with jemalloc 5.4.0 (C) | [crates.io](https://crates.io/crates/tikv-jemallocator/0.8.0) | Memory manager of the server on Linux, which gives unused memory back to the system ([measured](BENCHMARKS.md#memory-while-exploring-23-december-2026)). `MIT OR Apache-2.0`; jemalloc itself `BSD-2-Clause`, whose text goes into the release's licence file. Built from source, which needs a C compiler and `make`. |
| `jiff` 1.1.1 with `jiff-core` 1.1.1 | [crates.io](https://crates.io/crates/jiff/1.1.1) | Dates in `banned-players.json` and `banned-ips.json` (`created`, `expires`) and the expiry in the ban message: reading and writing `yyyy-MM-dd HH:mm:ss Z` with the offset of the server's time zone, which it reads from the system without the thread-safety problem of the `time` crate's local offset. Built with `std` and `tz-system` only. Licenses: `jiff`, `jiff-core` and the locked but not built for Linux `jiff-static` `Unlicense OR MIT`; `portable-atomic` and `portable-atomic-util` (other targets) `Apache-2.0 OR MIT`. MIT is compatible with Apache-2.0; the release notices include them. Replaces hand-written calendar code. |
| Java/Bedrock differences | [Microsoft Learn](https://learn.microsoft.com/en-us/minecraft/creator/documents/differencesbetweenbedrockandjava?view=minecraft-bedrock-stable) | Motivation for separate compatibility claims; not a protocol specification |
| GitHub Actions security | [GitHub Docs](https://docs.github.com/en/actions/reference/security/secure-use) | CI permissions and action pinning |
| M2 Java 26.3 release and protocol 777 | [Mojang version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json) and `version.json` in the [official server archive](https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar) | Version metadata only; no server code or assets copied |
| Java 26.3 packet IDs for the preview investigation | `generated/reports/packets.json` emitted by the [official server archive](https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar) using `java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports` | Generated report inspected locally, not copied into RustMC. Every identifier in `crates/rustmc-server/src/java_packets.rs` was checked against it on 12 November 2026 (50 of 50 matched); IDs must still be paired with client-observed field behavior |
| Java 26.3 login-finished fields | `ClientboundLoginFinishedPacket` and its `STREAM_CODEC` in the [official 26.3 server archive](https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar), inspected with `javap` | Confirmed the 26.3 response includes a game profile followed by a session UUID. RustMC independently encodes the fields; no Mojang bytecode or assets are checked in. |
| Java 26.3 known-pack fields | `ClientboundSelectKnownPacks` and `KnownPack.STREAM_CODEC` in the same official archive, inspected with `javap`; version from its `version.json` | Confirmed a list of namespace, ID, and version strings. The 26.3 client acknowledged RustMC's `minecraft:core` pack on 29 September 2026. No Mojang class or pack data is checked in. |
| M2 Bedrock 1.26.51 protocol 2193 | [Mojang protocol release](https://github.com/Mojang/bedrock-protocol-docs/releases/tag/v1.26.51) | Network identifier for discovery response; 26.52 hotfix not claimed |
| Unconnected UDP ping/pong envelope & offline handshake (0x01, 0x02, 0x05, 0x06, 0x07, 0x08, 0x19) | [RakNet message identifiers](https://github.com/facebookarchive/RakNet/blob/master/Source/MessageIdentifiers.h); system address layout from [`BitStream.h`](https://github.com/facebookarchive/RakNet/blob/1a169895a900c9fc4841c556e16514182b75faf8/Source/BitStream.h) and MTU derivation from [`RakPeer.cpp`](https://github.com/facebookarchive/RakNet/blob/1a169895a900c9fc4841c556e16514182b75faf8/Source/RakPeer.cpp) | Primary transport reference; RustMC codec and tests written independently. RakNet protocol version 11 for Bedrock has no primary source yet and needs a real-client check |

No game data, protocol fixtures, or generated assets are distributed in M0. Dependency updates require a new license and advisory review; unavailable advisory databases must be reported as unavailable.

M2's checked-in test bytes are independently constructed protocol probes, not captured client assets. Java 26.3 status was observed in the owner's running client on 29 September 2026. Bedrock discovery text still needs real-client observation before compatibility is marked tested. No new Cargo dependency was added for M2 discovery; the existing locked license policy remains unchanged.

The opt-in Java preview, removed in December 2026 together with this dependency, used `uuid` 1.28.0 (initially added at 1.26.1) to assign a fresh connection-scoped v4 session ID without implementing custom randomness. Its `getrandom` 0.4.3 dependency obtains entropy from the operating system; `cfg-if` 1.0.5 and target-specific `r-efi` 6.0.0 are transitive support packages. Their locked metadata declares `Apache-2.0 OR MIT`, `MIT OR Apache-2.0`, `MIT OR Apache-2.0`, and `MIT OR Apache-2.0 OR LGPL-2.1-or-later` respectively, so an Apache-2.0 option is available for each. The policy gate checks exact declarations and requires review on change. This is a metadata review, not a binary-distribution notice audit or security audit.

## Topics

Each page says what was measured or read, where and when. A new topic gets a
page of its own in `docs/provenance`, so that changes do not collide.

| Page | Holds |
| --- | --- |
| **Project** | |
| [Dependencies and licenses](provenance/dependencies.md) | License and locked Cargo dependency review; M1 dependency addition; Rust development utilities; TOML 1.1 dependency review |
| **World** | |
| [Terrain generation consultation log](provenance/terrain-consultation-log.md) | Terrain generation consultation log |
| [Terrain measured against saved worlds](provenance/terrain-measurements.md) | Vanilla oracle; Vanilla research review hardening; Java 26.3 motion heightmap review; Interpolated density cache; Second-seed save observation; Vertical biome save comparison; Unmodeled placement-modifier gap report; Oracle measurement attestation and denominators; Simple Overworld ground vegetation |
| [Chunk ids and the removed packet cache](provenance/chunk-ids.md) | Local Java 26.3 chunk ID table preparation; Operator-local preview packet cache |
| [Chunk engine and biome placement](provenance/chunk-engine.md) | Chunk engine; Biome placement from the official report |
| [Light](provenance/light.md) | Directional light occlusion for slabs, stairs, and partial blocks |
| [Saved files](provenance/saved-files.md) | Anvil chunk storage; Player files |
| **Blocks** | |
| [Breaking, placing and using blocks](provenance/blocks.md) | Player actions; Block placement; Doors and beds; Switchable blocks; Block reach distance; Survival digging, tools and harvest drops |
| [Fluids and falling blocks](provenance/fluids-and-falling-blocks.md) | Scheduled block and fluid ticks; Water, lava and buckets; Falling blocks and combined random verification; Where falling blocks come to rest |
| **Items and crafting** | |
| [Rule data](provenance/rule-data.md) | Vanilla 26.3 rule bundle and data provenance |
| [Inventory and crafting](provenance/inventory-and-crafting.md) | Inventory clicks and thrown items; Crafting recipes; Items held at death; Clicks in the 2x2 crafting grid; Crafting table window and recipe book |
| [Chests, barrels and furnaces](provenance/containers.md) | Chests and barrels; Furnaces, smokers, and blast furnaces; Fuels and chest lids from the data |
| **Players and mobs** | |
| [Chat](provenance/chat.md) | How messages are sent, and who gets them |
| [Visible players](provenance/visible-players.md) | Visible players: sneak, swing, equipment and skin layers |
| [Whitelist and bans](provenance/whitelist-and-bans.md) | Whitelist; bans of players and addresses |
| [Movement checks](provenance/movement-checks.md) | Which moves are undone, and when hovering ends the connection |
| [Commands](provenance/commands.md) | Teleporting with a direction |
| [World spawn](provenance/world-spawn.md) | Where a new world starts players, how they are spread, and where compasses point |
| [Block support](provenance/block-support.md) | What holds torches, rails, signs, doors, carpets and plants, and what falls without it |
| [Harmful blocks and fluids](provenance/harmful-blocks.md) | Lava, fire, drowning, suffocation, magma, cactus, campfires, powder snow and falls |
| [Hunger, eating and experience](provenance/hunger-and-experience.md) | Survival hunger, healing and starving; Eating and drinking; Experience orbs and `Set Experience` |
| [Animals and monsters](provenance/animals-and-monsters.md) | Cow animal behavior and protocol packets; Pig, sheep, and chicken packets and behavior; Hostile monsters, equipment, motion, and explosions |
| [Explosions](provenance/explosions.md) | Blast resistance of every block; which blocks break and what they drop |
| **Bedrock Edition** | |
| [Bedrock Edition](provenance/bedrock.md) | Bedrock session packets; Bedrock batch framing; Bedrock chunk packets |

## Block neighbour connections (17 and 22 December 2026)

Measured against the official 26.3 server with the block states of
`reports/blocks.json` and the block tags of the official data:

- **Side faces.** Fences, walls, panes and bars join a block with a full side
  face: full blocks, `composter`, `mud`, `soul_sand`, double slabs and 8 layers
  of snow, and one side of stairs, doors, open trapdoors, shelves, extended
  pistons and piston heads, by their direction. Leaves, shulker boxes,
  `barrier`, melons, pumpkins and chorus plants are never joined.
- **Families.** Wooden fences join each other; a nether brick fence only its
  own kind. Bars and panes join each other and walls. All of them join a fence
  gate that stands across their direction. A gate beside a wall is lowered
  (`in_wall`).
- **Walls.** A joined side is `tall` when the block above covers it. The post
  (`up`) stands under blocks of `#minecraft:wall_post_override`, under a wall
  with a post, where the sides do not form a straight line or a cross, and under
  a block that rests on the middle without a tall straight line below it.
- **Stairs.** The shape follows the stairs in front first, then behind, of the
  same half, unless stairs facing the same way stand on the other side.
- **Leaves** that a player places are `persistent=true`.
- **Verification (22 December).** The same clicks went to both servers: 54
  chosen cases and 250 random placements and breaks in a 5x3x5 space (seed
  202611), all 75 cells compared after each step. 304 checks, 0 differences.
- **Every block.** The official server set each block beside a fence (4,304
  shapes) and on a wall joined on all four sides (14,576 shapes), and RustMC's
  rules were run over the saved world: 0 differences. This found 443 wall cases
  that the chosen ones had missed: what a block covers often depends on the way
  it faces.
