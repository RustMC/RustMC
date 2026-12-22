# Chat

Measured on 22 December 2026 on the official Java 26.3 server in offline mode,
with two test players who noted every packet they got. The layouts are those of
minecraft.wiki `Java Edition protocol/Packets` (revision 3944637: Player Chat
Message, Disguised Chat Message, Chat Message, Client Information) and `Java
Edition protocol/Chat` (revision 3624820).

## Without signatures

- What a player types goes to everyone, also to the sender, as Player Chat
  Message with the chat type `chat`. The text is passed on as written: empty
  text and spaces at both ends stay. So do the time and the salt of the sender,
  even if the time is ten minutes old or before that of the last message.
- The first number counts the messages this one receiver got, from 0. Messages
  they do not get are not counted.
- A signature from a player who sent no key is left out; the message still goes
  out.
- `/say`, `/me` and `/msg` go out as Disguised Chat Message in the chat types
  `say_command`, `emote_command` and `msg_command_incoming`.
- The name of a player suggests `/tell <name> ` on a click, puts the name into
  the text on a shift-click and shows the player under the mouse. The console is
  the plain text `Server`.
- A tab or `§` in the text disconnects the sender with
  `multiplayer.disconnect.illegal_characters`.
- Claiming to have seen 50 messages after none was signed disconnects with
  `multiplayer.disconnect.chat_validation_failed`.

## The chat setting of a player

| Setting | Player Chat, Disguised Chat | System Chat | Their own chat |
| --- | --- | --- | --- |
| 0 full | shown | shown | sent |
| 1 commands only | not sent to them | shown | sent, but not shown to them |
| 2 hidden | not sent to them | not sent to them | refused with a red `chat.disabled.options` |

Other values count on in a circle: 3 is full, 4 is commands only, 5 and -1 are
hidden. `/say` works with every setting.

## Too much at once

Nine players wrote at different speeds, and with other values in
`server.properties`:

- A message adds 20 points and one point goes away per tick. At
  `chat-spam-threshold-seconds` (10) times 20 points the player is disconnected
  with `disconnect.spam`; the last message still goes out. So ten at once are
  too many, or 13 with a quarter of a second between them.
- Commands, known or not, have their own count and
  `command-spam-threshold-seconds`.
- 0 and -1 turn a limit off. Operators have none. What a player writes while
  their own chat is off is not counted.

## Joining and leaving

When a player joins, the others get a yellow System Chat Message
`multiplayer.player.joined` with the player's name, before the packets that show
the player. The joining player gets none. When a player leaves, is kicked or logs
in a second time, it is `multiplayer.player.left`, also before the other packets.
Nothing is said when the server stops. Who has chat set to "Hidden" does not get
them.

## Signed chat

For this the official server ran with a stand-in for the account service on the
same computer (`minecraft.api.discovery.host`), with made-up accounts and keys;
nothing was sent to Mojang. The rules in the wiki pages named above were tried
one by one, each with a player of its own. `CHAT` below is `chat.disabled.`,
`KICK` is `multiplayer.disconnect.`

**The key of a player** (Player Session)

| The client sends | Answer |
| --- | --- |
| A key the service signed | Everybody gets it (Player Info Update, Initialize Chat); so does who joins later |
| The same key again, also with another session id | Nothing; the old session goes on |
| A new key | Starts a new chain, also after a broken one |
| A new key that ends before the old one | `KICK` `expired_public_key` |
| A key signed by another service, for another player, or with another end | `KICK` `invalid_public_key_signature` |
| A key that has ended | Accepted, but others are told that there is no key |
| Something that is no key | Disconnected |

A message sent at the same moment as the key counts as one without a key. If the
service cannot be reached, keys are ignored and nobody's chat is signed.

**A message**

| The message | Answer |
| --- | --- |
| Fits | Sent on with its signature and index |
| Has no signature, but the player has a key | `CHAT` `missingProfileKey`; the next one is fine |
| Has a time before that of the last one | `CHAT` `out_of_order_chat` |
| Is signed over another text, index or list of seen messages | `CHAT` `invalid_signature` |
| Comes after one of the last two | `CHAT` `chain_broken`, until there is a new key |
| Comes after the end of the key | `CHAT` `expiredProfileKey` |

The time may be the same as before, ten minutes old or an hour ahead.

**Seen messages.** A client can only name messages among the last 20 signed ones
it was sent, its own included. Unsigned ones do not count. These claims
disconnect with `KICK` `chat_validation_failed`: more messages than were sent, a
negative number, a place without a message, one that was left out before, leaving
out one that was named before, and a wrong checksum. Checksum 0 is not checked.
Who never answers is disconnected with `too_many_pending_chats` after 4,077
messages.

**Short numbers.** Both sides remember 128 signatures. After each message its own
signature comes first, then the ones it names from last to first, then the
others. Three players sent 330 messages with random gaps, and a fourth joined
half-way: with this rule every number the server sent named the right signature,
and the full signature came exactly when the receiver did not have it.

**Commands.** `/say`, `/me` and the reason of `/kick` are signed like messages, in
the same chain. A signature for an argument that is not there, or
under another name, gives `CHAT` `invalid_command_signature` and breaks the chain.
Signed `/say` arrives as Player Chat Message with the type `say_command`.

**`enforce-secure-profile`** only matters with `online-mode`. Then Login (play)
says so, chat without a key gives `CHAT` `missingProfileKey`, and commands with a
message `CHAT` `invalid_command_signature`; other commands work.

## In RustMC

The tests in `protocol/chat/player.rs` hold one packet of each kind as the
official server sent it. Not the same yet:

- Every operator level counts as operator for the limits; only level 4 was
  measured.
- Only keys of 2048 bits are taken, which all real ones have. The official server
  also takes one of 1024 bits, and then disconnects at the first message.
- The reason of `/ban` is taken to be signed like that of `/kick`.
- Keys count for the limit of commands, since checking one takes time.
- How often the official server asks for the keys of the service is not known;
  RustMC asks at the start and once a day, and every five minutes after a failure.
- Without the service the setting `enforce-secure-profile` has no effect; the
  official server was only seen without the service in offline mode.
- A player whose name changed since the last visit should be announced with
  `multiplayer.player.joined.renamed` and the old name.
- `/me` and `/msg` do not exist.
- The names in replies to commands are plain text.
