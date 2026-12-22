//! The PlayerInfoUpdate packet codec.
//!
//! Why: one packet carries several kinds of news about players, and its fields
//! depend on which ones.
//! Only the server's own tests read the packet; they check what a client gets.

use super::*;

/// Clientbound `PlayerInfoUpdate` packet (packet ID 0x47 in Java 26.3 protocol 777).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfoUpdatePacket {
    pub actions: u8,
    pub entries: Vec<PlayerInfoEntry>,
}

impl PlayerInfoUpdatePacket {
    /// Creates a new `PlayerInfoUpdatePacket` with given action bitmask and entries.
    pub fn new(actions: u8, entries: Vec<PlayerInfoEntry>) -> Self {
        Self { actions, entries }
    }

    /// Creates a packet containing a single entry.
    pub fn single(actions: u8, entry: PlayerInfoEntry) -> Self {
        Self {
            actions,
            entries: vec![entry],
        }
    }

    /// Encodes only the unframed packet payload (actions bitmask + entry count + entries).
    pub fn encode_payload(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::new();
        out.push(self.actions);
        write_varint(self.entries.len() as i32, &mut out);

        for entry in &self.entries {
            write_uuid(&entry.uuid, &mut out);

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::AddPlayer) {
                check_chars(&entry.name, MAX_NAME_CHARS)?;
                write_string(&entry.name, &mut out);
                check_length(entry.properties.len(), MAX_PROPERTIES)?;
                write_varint(entry.properties.len() as i32, &mut out);
                for prop in &entry.properties {
                    check_chars(&prop.name, MAX_PROPERTY_NAME_CHARS)?;
                    check_chars(&prop.value, MAX_STRING_CHARS)?;
                    write_string(&prop.name, &mut out);
                    write_string(&prop.value, &mut out);
                    match &prop.signature {
                        Some(sig) => {
                            check_chars(sig, MAX_PROPERTY_SIGNATURE_CHARS)?;
                            write_bool(true, &mut out);
                            write_string(sig, &mut out);
                        }
                        None => {
                            write_bool(false, &mut out);
                        }
                    }
                }
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::InitializeChat) {
                match &entry.chat_session {
                    Some(session) => {
                        check_length(session.public_key.len(), MAX_PUBLIC_KEY_BYTES)?;
                        check_length(session.key_signature.len(), MAX_KEY_SIGNATURE_BYTES)?;
                        write_bool(true, &mut out);
                        write_uuid(&session.session_id, &mut out);
                        out.extend_from_slice(&session.expires_at.to_be_bytes());
                        write_byte_array(&session.public_key, &mut out);
                        write_byte_array(&session.key_signature, &mut out);
                    }
                    None => {
                        write_bool(false, &mut out);
                    }
                }
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::UpdateGameMode) {
                write_varint(entry.game_mode.id(), &mut out);
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::UpdateListed) {
                write_bool(entry.listed, &mut out);
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::UpdateLatency) {
                write_varint(entry.latency, &mut out);
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::UpdateDisplayName) {
                match &entry.display_name {
                    Some(name) => {
                        write_bool(true, &mut out);
                        write_display_name_nbt(name, &mut out)?;
                    }
                    None => {
                        write_bool(false, &mut out);
                    }
                }
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::UpdateListOrder) {
                write_varint(entry.list_order, &mut out);
            }

            if PlayerInfoAction::is_set(self.actions, PlayerInfoAction::UpdateHat) {
                write_bool(entry.show_hat, &mut out);
            }
        }

        Ok(out)
    }

    /// Decodes an unframed packet payload (actions bitmask + entry count + entries).
    pub fn decode_payload(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut cursor = 0;
        if payload.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let actions = payload[cursor];
        cursor += 1;

        let (entry_count, n) = read_varint(&payload[cursor..])?;
        cursor += n;
        if entry_count < 0 {
            return Err(ProtocolError::MalformedVarInt);
        }
        let entry_count = entry_count as usize;

        let mut entries = Vec::with_capacity(entry_count.min(1024));

        for _ in 0..entry_count {
            let (uuid, n) = read_uuid(&payload[cursor..])?;
            cursor += n;

            let mut entry = PlayerInfoEntry {
                uuid,
                ..Default::default()
            };

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::AddPlayer) {
                let (name, n) = read_string(&payload[cursor..], MAX_NAME_CHARS)?;
                cursor += n;
                entry.name = name;

                let (prop_count, n) = read_varint(&payload[cursor..])?;
                cursor += n;
                if prop_count < 0 {
                    return Err(ProtocolError::MalformedVarInt);
                }
                let prop_count = prop_count as usize;
                check_length(prop_count, MAX_PROPERTIES)?;
                let mut props = Vec::with_capacity(prop_count);
                for _ in 0..prop_count {
                    let (prop_name, n) = read_string(&payload[cursor..], MAX_PROPERTY_NAME_CHARS)?;
                    cursor += n;
                    let (prop_val, n) = read_string(&payload[cursor..], MAX_STRING_CHARS)?;
                    cursor += n;
                    let (has_sig, n) = read_bool(&payload[cursor..])?;
                    cursor += n;
                    let sig = if has_sig {
                        let (sig_str, n) =
                            read_string(&payload[cursor..], MAX_PROPERTY_SIGNATURE_CHARS)?;
                        cursor += n;
                        Some(sig_str)
                    } else {
                        None
                    };
                    props.push(ProfileProperty {
                        name: prop_name,
                        value: prop_val,
                        signature: sig,
                    });
                }
                entry.properties = props;
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::InitializeChat) {
                let (has_chat, n) = read_bool(&payload[cursor..])?;
                cursor += n;
                if has_chat {
                    let (session_id, n) = read_uuid(&payload[cursor..])?;
                    cursor += n;
                    let (expires_at, _) = java_wire::read_i64_be(&payload[cursor..])
                        .map_err(|_| ProtocolError::UnexpectedEof)?;
                    cursor += 8;

                    let (public_key, n) =
                        read_byte_array(&payload[cursor..], MAX_PUBLIC_KEY_BYTES)?;
                    cursor += n;

                    let (key_signature, n) =
                        read_byte_array(&payload[cursor..], MAX_KEY_SIGNATURE_BYTES)?;
                    cursor += n;

                    entry.chat_session = Some(ChatSessionData {
                        session_id,
                        expires_at,
                        public_key,
                        key_signature,
                    });
                } else {
                    entry.chat_session = None;
                }
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::UpdateGameMode) {
                let (mode_id, n) = read_varint(&payload[cursor..])?;
                cursor += n;
                entry.game_mode = GameMode::from_id(mode_id)?;
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::UpdateListed) {
                let (listed, n) = read_bool(&payload[cursor..])?;
                cursor += n;
                entry.listed = listed;
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::UpdateLatency) {
                let (latency, n) = read_varint(&payload[cursor..])?;
                cursor += n;
                entry.latency = latency;
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::UpdateDisplayName) {
                let (has_display, n) = read_bool(&payload[cursor..])?;
                cursor += n;
                if has_display {
                    let (display_name, n) =
                        read_display_name_nbt(&payload[cursor..], MAX_STRING_CHARS)?;
                    cursor += n;
                    entry.display_name = Some(display_name);
                } else {
                    entry.display_name = None;
                }
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::UpdateListOrder) {
                let (list_order, n) = read_varint(&payload[cursor..])?;
                cursor += n;
                entry.list_order = list_order;
            }

            if PlayerInfoAction::is_set(actions, PlayerInfoAction::UpdateHat) {
                let (show_hat, n) = read_bool(&payload[cursor..])?;
                cursor += n;
                entry.show_hat = show_hat;
            }

            entries.push(entry);
        }

        if cursor < payload.len() {
            return Err(ProtocolError::TrailingData {
                remaining: payload.len() - cursor,
            });
        }

        Ok(Self { actions, entries })
    }
}

// ---------------------------------------------------------------------------
// Protocol wire codec helpers
// ---------------------------------------------------------------------------
