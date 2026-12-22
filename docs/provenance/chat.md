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

## In RustMC

The tests in `protocol/chat/player.rs` hold one packet of each kind as the
official server sent it. Not the same yet:

- Every operator level counts as operator for the limits; only level 4 was
  measured.
- Messages are never signed, and the count of seen messages is not checked.
- `/me` and `/msg` do not exist.
- The names in replies to commands are plain text.
