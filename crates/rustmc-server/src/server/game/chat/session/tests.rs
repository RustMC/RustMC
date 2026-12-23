//! Every way a message can fail to fit, with the answers of the official
//! server.

use super::*;
use crate::net::chat_keys::tests::TestKey;

const SENDER: [u8; 16] = [3; 16];
const SESSION: [u8; 16] = [9; 16];
const HOUR: i64 = 60 * 60 * 1000;

fn session(expires_at: i64) -> ChatSession {
    let public_key = TestKey::player().der();
    let key = PlayerKey::from_der(&public_key).expect("key");
    let sent = SessionUpdate {
        session_id: SESSION,
        expires_at,
        public_key,
        key_signature: Vec::new(),
    };
    ChatSession::new(sent, key)
}

/// Sends `text` signed as the `index`-th message.
fn send(session: &mut ChatSession, index: i32, timestamp: i64, text: &str) -> Result<i32, Refused> {
    let signature = TestKey::player().sign(&SignedBody {
        sender: &SENDER,
        session_id: &SESSION,
        index,
        salt: 5,
        timestamp,
        text,
        seen: &[],
    });
    let written = Written {
        text,
        timestamp,
        salt: 5,
        signature: Some(&signature),
        seen: &[],
    };
    session.check(&SENDER, &written).map(|signed| signed.index)
}

#[test]
fn messages_in_order_are_accepted_whatever_their_time() {
    let mut chat = session(millis_now() + HOUR);
    // Ten minutes old, the same time again, and an hour ahead.
    let start = millis_now() - HOUR / 6;
    assert_eq!(send(&mut chat, 0, start, "old"), Ok(0));
    assert_eq!(send(&mut chat, 1, start, "same time"), Ok(1));
    assert_eq!(send(&mut chat, 2, start + HOUR, "ahead"), Ok(2));
}

#[test]
fn after_one_that_does_not_fit_nothing_is_accepted() {
    let now = millis_now();
    for (index, time, why) in [
        (2, now, Refused::Invalid),
        (0, now, Refused::Invalid),
        (1, now - 1, Refused::OutOfOrder),
    ] {
        let mut chat = session(now + HOUR);
        assert_eq!(send(&mut chat, 0, now, "first"), Ok(0));
        assert_eq!(send(&mut chat, index, time, "next"), Err(why));
        assert_eq!(send(&mut chat, 1, now, "after"), Err(Refused::Broken));
    }
}

#[test]
fn a_message_without_signature_is_refused_but_breaks_nothing() {
    let now = millis_now();
    let mut chat = session(now + HOUR);
    assert_eq!(send(&mut chat, 0, now, "first"), Ok(0));
    let plain = Written {
        text: "plain",
        timestamp: now,
        salt: 0,
        signature: None,
        seen: &[],
    };
    assert_eq!(chat.check(&SENDER, &plain).err(), Some(Refused::NoKey));
    assert_eq!(send(&mut chat, 1, now, "after"), Ok(1));
}

#[test]
fn a_key_that_has_ended_signs_nothing() {
    let now = millis_now();
    let mut chat = session(now - 1);
    assert!(chat.has_ended());
    assert_eq!(send(&mut chat, 0, now, "late"), Err(Refused::KeyEnded));
    assert_eq!(send(&mut chat, 0, now, "again"), Err(Refused::KeyEnded));
}
