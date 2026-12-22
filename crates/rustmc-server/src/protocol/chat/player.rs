//! Messages of players and of commands such as `/say`, with their chat type.
//!
//! Why: the client shows these with the sender's name to click and hover, and
//! lets a player hide them or block the sender. Text from the server itself
//! has none of that.
//! Done: messages with and without a signature.
//! TODO: text that the server changed or filtered.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (Player Chat
//! Message, Disguised Chat Message) and packets of the official 26.3 server
//! (docs/provenance/chat.md).

use super::component::{TAG_COMPOUND, TAG_END, TAG_STRING, put_nbt_named, put_nbt_string};
use super::signing::{Signature, SignatureMemory};
use super::{ProtocolError, put_varint};
use crate::java_wire::put_string;

/// Bytes in a UUID.
const UUID_BYTES: usize = 16;
const TAG_LIST: u8 = 9;
const TAG_INT_ARRAY: u8 = 11;
/// Nothing of the text is hidden by a filter.
const NOT_FILTERED: u32 = 0;

/// Who a message is from.
#[derive(Debug, Clone, Copy)]
pub enum ChatName<'a> {
    Player {
        name: &'a str,
        uuid: &'a [u8; UUID_BYTES],
    },
    /// The console.
    Plain(&'a str),
}

impl ChatName<'_> {
    /// The name as network NBT.
    fn write(self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        match self {
            Self::Plain(name) => {
                out.push(TAG_STRING);
                put_nbt_string(name, out)
            }
            Self::Player { name, uuid } => {
                out.push(TAG_COMPOUND);
                put_player_name(name, uuid, out)
            }
        }
    }
}

/// The fields of a player's name, which suggests `/tell` on a click and shows
/// the player when the mouse is over it.
fn put_player_name(
    name: &str,
    uuid: &[u8; UUID_BYTES],
    out: &mut Vec<u8>,
) -> Result<(), ProtocolError> {
    let field = |key: &str, value: &str, out: &mut Vec<u8>| {
        put_nbt_named(TAG_STRING, key, out)?;
        put_nbt_string(value, out)
    };
    put_nbt_named(TAG_COMPOUND, "click_event", out)?;
    field("action", "suggest_command", out)?;
    field("command", &format!("/tell {name} "), out)?;
    out.push(TAG_END);
    field("insertion", name, out)?;
    field("text", name, out)?;
    put_nbt_named(TAG_COMPOUND, "hover_event", out)?;
    field("name", name, out)?;
    field("action", "show_entity", out)?;
    field("id", "minecraft:player", out)?;
    put_nbt_named(TAG_INT_ARRAY, "uuid", out)?;
    // Four ints of four bytes each.
    out.extend_from_slice(&((UUID_BYTES / 4) as i32).to_be_bytes());
    out.extend_from_slice(uuid);
    out.push(TAG_END);
    out.push(TAG_END);
    Ok(())
}

/// The body of System Chat Message that says in yellow what a player did;
/// `text` is a key the client translates, with the player's name in it.
pub fn player_notice(
    text: &str,
    name: &str,
    uuid: &[u8; UUID_BYTES],
) -> Result<Vec<u8>, ProtocolError> {
    let mut out = vec![TAG_COMPOUND];
    put_nbt_named(TAG_LIST, "with", &mut out)?;
    out.push(TAG_COMPOUND);
    out.extend_from_slice(&1i32.to_be_bytes());
    put_player_name(name, uuid, &mut out)?;
    for (key, value) in [("color", "yellow"), ("translate", text)] {
        put_nbt_named(TAG_STRING, key, &mut out)?;
        put_nbt_string(value, &mut out)?;
    }
    out.push(TAG_END);
    out.push(0); // in the chat box, not above the hotbar
    Ok(out)
}

/// The chat type `kind`, an id of the registry `chat_type`, with its sender
/// and no target.
fn put_chat_type(kind: u32, from: ChatName<'_>, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
    // 0 would mean that the type itself follows instead of an id.
    put_varint(kind + 1, out);
    from.write(out)?;
    out.push(0);
    Ok(())
}

/// The signature of a message and what it covers besides the text.
#[derive(Debug, Clone)]
pub struct Signed {
    pub signature: Signature,
    /// Its place among the sender's messages.
    pub index: i32,
    /// The messages the sender had seen, oldest first.
    pub seen: Vec<Signature>,
}

/// A message a player typed.
#[derive(Debug, Clone, Copy)]
pub struct PlayerChat<'a> {
    pub name: &'a str,
    pub uuid: &'a [u8; UUID_BYTES],
    pub text: &'a str,
    /// When and with which salt the sender's client sent it.
    pub timestamp: i64,
    pub salt: i64,
    /// Id of the chat type.
    pub kind: u32,
    pub signed: Option<&'a Signed>,
}

impl PlayerChat<'_> {
    /// The body of Player Chat Message as the `index`-th one of a receiver who
    /// remembers `memory`.
    pub fn body(&self, index: u32, memory: &SignatureMemory) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::new();
        put_varint(index, &mut out);
        out.extend_from_slice(self.uuid);
        match self.signed {
            Some(signed) => {
                put_varint(signed.index.cast_unsigned(), &mut out);
                out.push(1);
                out.extend_from_slice(&signed.signature[..]);
            }
            None => {
                put_varint(0, &mut out);
                out.push(0);
            }
        }
        put_string(self.text, &mut out);
        out.extend_from_slice(&self.timestamp.to_be_bytes());
        out.extend_from_slice(&self.salt.to_be_bytes());
        let seen = self.signed.map_or(&[][..], |signed| &signed.seen);
        put_varint(seen.len() as u32, &mut out);
        for signature in seen {
            // 0 means that the signature follows, since they do not have it.
            match memory.number_of(signature) {
                Some(number) => put_varint(number as u32 + 1, &mut out),
                None => {
                    out.push(0);
                    out.extend_from_slice(&signature[..]);
                }
            }
        }
        out.push(0); // the text is as the sender wrote it
        put_varint(NOT_FILTERED, &mut out);
        let from = ChatName::Player {
            name: self.name,
            uuid: self.uuid,
        };
        put_chat_type(self.kind, from, &mut out)?;
        Ok(out)
    }
}

/// The body of System Chat Message that tells a player why nobody got what they
/// wrote; `reason` is a key the client translates.
pub fn chat_refused(reason: &str) -> Result<Vec<u8>, ProtocolError> {
    let mut out = vec![TAG_COMPOUND];
    for (key, value) in [("color", "red"), ("translate", reason)] {
        put_nbt_named(TAG_STRING, key, &mut out)?;
        put_nbt_string(value, &mut out)?;
    }
    out.push(TAG_END);
    out.push(0); // in the chat box, not above the hotbar
    Ok(out)
}

/// The body of Disguised Chat Message: `text` of a command, in the chat type
/// `kind` but from nobody the client could check.
pub fn disguised_chat(text: &str, kind: u32, from: ChatName<'_>) -> Result<Vec<u8>, ProtocolError> {
    let mut out = super::ChatComponent::text(text).to_network_nbt()?;
    put_chat_type(kind, from, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANNA: [u8; UUID_BYTES] = [
        0xea, 0x28, 0x31, 0x20, 0xd7, 0x53, 0x34, 0x79, 0x90, 0x32, 0x9e, 0x51, 0xbb, 0xc1, 0xb8,
        0xc0,
    ];

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn a_players_message_is_the_one_of_the_official_server() {
        let body = PlayerChat {
            name: "Anna",
            uuid: &ANNA,
            text: "again",
            timestamp: 0x01a2_9edb_f0b1,
            salt: 0,
            kind: 0,
            signed: None,
        }
        .body(1, &SignatureMemory::default())
        .expect("body");
        assert_eq!(
            hex(&body),
            concat!(
                "01ea283120d753347990329e51bbc1b8c0000005616761696e000001a29edbf0b1",
                "0000000000000000000000010a0a000b636c69636b5f6576656e74080006616374",
                "696f6e000f737567676573745f636f6d6d616e64080007636f6d6d616e64000b2f",
                "74656c6c20416e6e612000080009696e73657274696f6e0004416e6e6108000474",
                "6578740004416e6e610a000b686f7665725f6576656e740800046e616d65000441",
                "6e6e61080006616374696f6e000b73686f775f656e74697479080002696400106d",
                "696e6563726166743a706c617965720b00047575696400000004ea283120d75334",
                "7990329e51bbc1b8c0000000"
            )
        );
    }

    #[test]
    fn a_player_who_joins_is_announced_as_by_the_official_server() {
        let body = player_notice("multiplayer.player.joined", "Anna", &ANNA).expect("body");
        assert_eq!(
            hex(&body),
            concat!(
                "0a090004776974680a000000010a000b636c69636b5f6576656e74080006616374",
                "696f6e000f737567676573745f636f6d6d616e64080007636f6d6d616e64000b2f",
                "74656c6c20416e6e612000080009696e73657274696f6e0004416e6e6108000474",
                "6578740004416e6e610a000b686f7665725f6576656e740800046e616d65000441",
                "6e6e61080006616374696f6e000b73686f775f656e74697479080002696400106d",
                "696e6563726166743a706c617965720b00047575696400000004ea283120d75334",
                "7990329e51bbc1b8c0000008",
                "0005636f6c6f72000679656c6c6f770800097472616e736c61746500196d756c74",
                "69706c617965722e706c617965722e6a6f696e65640000"
            )
        );
    }

    #[test]
    fn say_from_the_console_is_the_one_of_the_official_server() {
        let body = disguised_chat("from console", 4, ChatName::Plain("Server")).expect("body");
        assert_eq!(
            hex(&body),
            "08000c66726f6d20636f6e736f6c650508000653657276657200"
        );
    }
}
