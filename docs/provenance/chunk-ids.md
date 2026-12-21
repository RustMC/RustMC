# Chunk ids and the removed packet cache

Part of the [sources](../PROVENANCE.md) of RustMC.

## Local Java 26.3 chunk ID table preparation (2 October 2026)

`prepare_chunk_registry` reads the owner-generated official `blocks.json`
report and RustMC's existing local biome manifest. It derives protocol state
IDs from the report, aliases bare material-rule block names to each reported
default state, and writes a versioned JSON table outside Git. The table and
game report are local data, not redistributed RustMC source. A smoke test
encoded two generated columns with the derived IDs. No competing server code
or architecture was consulted for this tool.

## Operator-local preview packet cache (2 October 2026)

`sha2 0.11.1` (RustCrypto, `MIT OR Apache-2.0`) hashes the preview cache's
operator-provisioned inputs and packet bytes for invalidation and corruption
detection. It was first pinned at `0.10.9`, whose new locked transitive was
`cpufeatures 0.2.17`; the 0.11 line raises that to `cpufeatures 0.3.1` and
moves the shared digest stack to `digest 0.11.3`, `block-buffer 0.12.1`,
`crypto-common 0.2.2`, `hybrid-array 0.4.15`, and `typenum 1.20.1` (each
`MIT OR Apache-2.0`). The 0.11 line adds an `oid` default feature that RustMC
does not use, so `sha2` is now requested with `default-features = false`,
which keeps `const-oid` out of the lock: the cache hashes into fixed arrays.
`generic-array` and `version_check` leave the lock. Each declares an
Apache-2.0-compatible option. This is a local integrity check, not authentication or custom
cryptography. The cache is an immutable rendering artifact and does not save
player edits. The dependency license policy records every package above and
its reviewed ledger was refreshed with this change; the on-disk framing, the
`rustmc-preview-cache-v3` cache-identity tag, and the SHA-256 digests they
cover are unchanged, the digest output having been re-verified byte-identical
to the 0.10 stack by the known-answer tests
`preview_cache::tests::digests_match_the_0_10_stack` and
`preview_cache::tests::streamed_updates_match_the_0_10_stack`, the second
feeding the same inputs through repeated `update` calls, because that is how
the cache actually hashes a record.
