# Compatibility

Which Minecraft versions RustMC talks to, and how far each area is.
[PARITY.md](PARITY.md) has the measurements feature by feature;
[STAGE.md](STAGE.md) is the short version.

## Versions

| Edition | Version | Network protocol | State |
| --- | --- | ---: | --- |
| Java | 26.3 | 777 | Supported. Other versions see the server in their list but cannot join. |
| Bedrock | 1.26.51 | 2193 | Cannot join. Only the first connection steps exist, and the server does not use them yet. |

Java 26.3 and its protocol number come from Mojang's
[version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json)
and the `version.json` in the
[official server download](https://piston-data.mojang.com/v1/objects/33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c/server.jar).
The Bedrock version is the newest one with a published stable protocol number
when it was chosen on 29 September 2026
([Mojang's 1.26.51 protocol release](https://github.com/Mojang/bedrock-protocol-docs/releases/tag/v1.26.51)).

## Java 26.3

`Tested` means tried with the real client or compared with the official server,
within the limits given.

| Area | State | Limits |
| --- | --- | --- |
| Server list | Tested | |
| Joining in offline mode | Tested | |
| Joining in online mode | Built, not tested | Never tried with a real account ([#170](https://github.com/RustMC/RustMC/issues/170)) |
| Overworld | Tested, partial | No structures; about 98% of blocks equal in the measured worlds |
| Nether and End | Missing | |
| Breaking, placing and using blocks | Tested, partial | No redstone; see PARITY.md for each kind of block |
| Inventory, crafting, furnaces, chests | Tested, partial | No enchanting, brewing, anvils, smithing or stonecutting in play. Rules for several of these exist as library code that the server does not use yet |
| Survival: health, hunger, tools, experience | Tested, partial | See PARITY.md |
| Animals and monsters | Tested, partial | Eight kinds |
| Commands and chat | Tested, partial | [COMMANDS.md](COMMANDS.md) lists the commands; chat is not signed |
| World files | Tested, partial | Overworld chunks, players, chests and furnaces in the official formats |

## Bedrock 1.26.51

The goal is that Bedrock players join the same world without a plugin or a
proxy. What exists is the unconnected ping and the first RakNet connection
steps, tested with made-up packets only. No Bedrock client has tried them, and
the server does not open a Bedrock port.

The shared world follows Java's rules. Bedrock support would translate what
players do and see; it does not promise Bedrock's own mechanics.
