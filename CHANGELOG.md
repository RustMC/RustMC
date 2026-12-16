# Changelog

## Unreleased — saves

- Fixed saved files becoming unreadable when they hold an empty list, as most player files and many chunks of the official server do.
- Fixed names and signs with emoji being treated as damaged data.
## Unreleased — playable server

- Fixed real 26.3 clients being disconnected after joining: the teleport confirmation is accepted in the form they send.
- Fixed clients staying on the loading screen after a respawn.
- Fixed blocks not breaking in Survival with the official client, which numbers "finished digging" differently than documented.
- Fixed falls without damage when the client reports the landing without a position.

## Unreleased — preview runtime hardening

- Fixed the preview chunk cache serving packets built by an older generator: its key now includes a build-time fingerprint of the generator and encoder sources.
- Preview play sessions now use `preview_session_lifetime_ms` (default 600 s, as before) and a per-second read budget, `preview_read_bytes_per_second`, instead of fixed 600 s / 1 MiB caps that closed long sessions.
- Cache writes no longer hold the cache lock during file I/O and fsync, so disk latency cannot stall the network loop.
- Chunk workers can now be handed several requests per poll, and a worker that cannot load its inputs logs why.
- The preview no longer disconnects a client that middle-clicks a block or entity or closes its inventory.
- A login attempt on a discovery-only server or with the wrong protocol now receives a login disconnect with a reason instead of a silent close.
- Java packet IDs now come from one module checked against the official 26.3 packet report; `preview_seed` accepts the full signed 64-bit range.
- CI builds rustdoc with warnings denied.

## Unreleased — opt-in Overworld terrain probe

- Added bounded parallel generation of operator-provisioned Java 26.3 Overworld chunks behind an explicit loopback preview setting. The original terrain preview remains the default.
- Added a local, size-bounded immutable chunk packet cache and a spawn prewarmer; it does not save block edits or player state.
- Reduced measured cold generation cost on a pinned four-chunk sweep by about 10.6% through equivalent noise arithmetic, and combined completed chunks into bounded acknowledged batches. Exact vanilla parity and full-client loading speed remain unverified.
- Added bounded X/Z memoization for horizontal shift noise during cold vanilla-preview generation; a local 4×4-chunk sweep improved, with nine encoded packets unchanged. Feature-stage generation and client-visible speed remain open.
- Corrected the read-only region oracle's chunk-length handling for unpadded Java 26.3 save files and recorded a seed-2027 comparison sample.
- Prefer the forward edge within square chunk shells during movement and let stationary players use the configured worker pool for outer cold chunks, while keeping the same bounded maximum.
- Use `rustc-hash` for bounded coordinate caches in the Overworld generator. A ten-run, cold four-chunk seed-2027 sample improved from a 1.134 s median to 1.062 s; packet bytes matched the prior build for 49 seed-2027 and nine seed-2026 chunks. Client loading speed remains unmeasured.
- Fill the three-chunk square around the player before sending farther chunks in the Java preview, preventing early far results from appearing beside nearby gaps. Cold chunks can still take time to generate.

## Unreleased — Milestone 2 discovery

- Added bounded Java 26.3 status/ping and Bedrock 1.26.51 UDP discovery paths with independent codec and process tests. Java server-list status was observed in a matching client; Bedrock real-client evidence remains open. Login and world remain absent.
- Added an independent, deterministic seeded terrain prototype and raw generation-only measurement utility. It is not yet sent to a client.
- Added an opt-in, loopback-only Java login and known-pack exchange experiment for 26.3. A matching client acknowledged the known pack, then timed out awaiting registry data. It is unauthenticated and stops before complete configuration/play; no playable world exists.

## Milestone 1

- Added a bounded loopback-only development listener, strict runtime configuration, lifecycle events, signal shutdown, and process integration tests.
- Added raw startup measurement tooling and a locked dependency-license CI gate. No playable world exists.

## Milestone 0 foundation

- Drafted independent architecture, compatibility boundaries, decisions, and contributor policies.
- Added one-package Rust bootstrap CLI with configuration validation, tests, and CI configuration.

No playable server or release exists.
