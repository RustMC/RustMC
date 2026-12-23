//! Signed chat over a real connection.
//!
//! Why: the key, the check, the seen messages and the packets only make sense
//! together.

use super::*;
use crate::net::chat_keys::ServiceKeys;
use crate::net::chat_keys::tests::TestKey;
use crate::protocol::chat::{Signature, SignedBody};

/// The account service with a made-up key.
struct KeyService;

impl SessionVerifier for KeyService {
    fn has_joined(&self, _: &str, _: &str) -> Result<Option<GameProfile>, VerifyError> {
        Ok(None)
    }

    fn account_named(&self, _: &str) -> Result<Option<GameProfile>, VerifyError> {
        Ok(None)
    }

    fn chat_keys(&self) -> Result<ServiceKeys, VerifyError> {
        Ok(TestKey::service().as_service())
    }
}

const SESSION: [u8; 16] = [5; 16];

/// Player Session with a key that `uuid` got from the service.
fn session(uuid: &[u8; 16]) -> Vec<u8> {
    let key = TestKey::player().der();
    let expires_at = i64::MAX;
    let vouched = TestKey::service().vouch(uuid, expires_at, &key);
    let mut body = SESSION.to_vec();
    body.extend(expires_at.to_be_bytes());
    for part in [key, vouched] {
        put_varint(part.len() as u32, &mut body);
        body.extend(part);
    }
    body
}

/// Chat Message number `index` of `sender`, who saw `seen`; `new` messages came
/// since their last one.
fn chat(sender: &[u8; 16], index: i32, new: u8, seen: &[Signature]) -> (Vec<u8>, Signature) {
    let text = "signed";
    let signature = TestKey::player().sign(&SignedBody {
        sender,
        session_id: &SESSION,
        index,
        salt: 1,
        timestamp: 2,
        text,
        seen,
    });
    let mut body = Vec::new();
    put_string(text, &mut body);
    body.extend(2i64.to_be_bytes());
    body.extend(1i64.to_be_bytes());
    body.push(1);
    body.extend(&signature[..]);
    body.push(new);
    // The newest places of the 20, and no checksum.
    let places = ((1u32 << seen.len()) - 1) << (20 - seen.len());
    body.extend(&places.to_le_bytes()[..3]);
    body.push(0);
    (body, signature)
}

#[test]
fn signed_chat_reaches_others_with_its_signature_and_false_claims_disconnect() {
    let server = start(false, Some(Arc::new(KeyService)));
    let mut writer = join_playing(server.address, "Writer");
    let mut reader = join_playing(server.address, "Reader");
    let uuid = offline_uuid("Writer");
    receive_until(&mut writer, play::clientbound::CHUNK_BATCH_FINISHED);
    receive_until(&mut reader, play::clientbound::CHUNK_BATCH_FINISHED);

    writer.send(play::serverbound::CHAT_SESSION_UPDATE, &session(&uuid));
    let key = loop {
        let info = receive_until(&mut reader, play::clientbound::PLAYER_INFO_UPDATE).body;
        if info[0] == 0x02 {
            break info;
        }
    };
    assert_eq!(key[2..18], uuid);
    assert_eq!(key[18], 1, "has a key");
    assert_eq!(key[19..35], SESSION);

    let (first, signature) = chat(&uuid, 0, 0, &[]);
    writer.send(play::serverbound::CHAT, &first);
    let heard = receive_until(&mut reader, play::clientbound::PLAYER_CHAT).body;
    // Its index, that it is signed, and the signature.
    assert_eq!(heard[17..19], [0, 1]);
    assert_eq!(heard[19..275], signature[..]);

    // The second names the first, which the reader knows by a number.
    let (second, _) = chat(&uuid, 1, 1, &[signature]);
    writer.send(play::serverbound::CHAT, &second);
    let heard = receive_until(&mut reader, play::clientbound::PLAYER_CHAT).body;
    assert_eq!(heard[17], 1);
    let after_text = 275 + 1 + "signed".len() + 16;
    assert_eq!(heard[after_text..after_text + 2], [1, 1]);

    // More messages than there were.
    writer.send(play::serverbound::CHAT_ACK, &[9]);
    let reason = receive_until(&mut writer, play::clientbound::DISCONNECT).body;
    let text = b"chat_validation_failed";
    assert!(reason.windows(text.len()).any(|part| part == text));
}
