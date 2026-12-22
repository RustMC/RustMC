# Bedrock Edition

Part of the [sources](../PROVENANCE.md) of RustMC.

## Bedrock session packets

The session packets target protocol 2193 / 1.26.51 and take field order, widths, and packet IDs from Mojang's [1.26.51 schema](https://github.com/Mojang/bedrock-protocol-docs/releases/tag/v1.26.51) (commit `8667debe0adad27de6c692c88942c489a1193206`) and its [primitives reference](https://mojang.github.io/bedrock-protocol-docs/1.26.51/primitives/). The schema omits numeric enum values, and Mojang's generated pages number entries by position, which contradicts its own changelog for `GameType` (`Spectator(6)`, protocol 503). Enum values therefore come from the [Minecraft Wiki data types page](https://minecraft.wiki/w/Bedrock_Edition_protocol/Data_Types), revision 3867656. Three encodings remain unconfirmed by any primary source: the Login `Connection Request` contents, the NBT form of `StartGame` `Player Property Data`, and the `int8` plus `Compression` form of `Player Permissions`. RustMC sends value 0 for the last so both readings give the same byte. Tests use hand-written bytes from these sources; no Bedrock client has joined RustMC. Login is unauthenticated: the session reads the display name, XUID, and public key a Login packet claims and does not verify any JWT signature or certificate chain, so these values must not be trusted until verification is implemented. The session state machine is not connected to the network runtime.

## Bedrock batch framing

`rustmc-server` depends directly on `flate2 1.1.10` (`MIT OR Apache-2.0`, Rust backend only) to compress and inflate Bedrock batches. Mojang's [1.26.51 schema](https://github.com/Mojang/bedrock-protocol-docs/releases/tag/v1.26.51) defines the negotiated algorithms and threshold rule but not the outer batch. The `0xFE` marker, the selector values, and raw DEFLATE follow the [Minecraft Wiki protocol page](https://minecraft.wiki/w/Bedrock_Edition_protocol), revision 3866014. That page is community documentation, so these facts stay unconfirmed until a real 1.26.51 client exchanges batches with RustMC.

## Bedrock chunk packets

`LevelChunkPacket` header field order and widths follow `LevelChunkPacketPayload.json` in Mojang's [1.26.51 schema](https://github.com/Mojang/bedrock-protocol-docs/releases/tag/v1.26.51) (commit `8667debe0adad27de6c692c88942c489a1193206`). That schema leaves the chunk data opaque, so the sub-chunk, block palette, and biome storage layouts have no primary source. They, and the presence rules for the blob-ID array and `Client Request SubChunk Limit`, stay unverified until a real 1.26.51 client loads a RustMC chunk.
