//! Tests of the keys behind signed chat, and made-up keys for other tests.

use std::sync::{Arc, OnceLock};

use super::*;
use crate::protocol::chat::{Signature, SignedBody};
use rsa::pkcs8::EncodePublicKey;

/// A key pair made for the tests: one stands for the account service, one for
/// a player.
pub struct TestKey(rsa::PrivateKey);

impl TestKey {
    fn generate() -> Self {
        Self(rsa::PrivateKey::new(&mut getrandom::SysRng, SIGNATURE_BYTES * 8).expect("key"))
    }

    /// The key of the service. Made once, since that takes a while.
    pub fn service() -> &'static Self {
        static KEY: OnceLock<TestKey> = OnceLock::new();
        KEY.get_or_init(Self::generate)
    }

    pub fn player() -> &'static Self {
        static KEY: OnceLock<TestKey> = OnceLock::new();
        KEY.get_or_init(Self::generate)
    }

    pub fn der(&self) -> Vec<u8> {
        let der = self.0.to_public_key().to_public_key_der().expect("DER");
        der.into_vec()
    }

    /// The answer of a service that has this key.
    pub fn as_service(&self) -> ServiceKeys {
        let key = BASE64.encode(self.der());
        let answer = format!(r#"{{"playerCertificateKeys":[{{"publicKey":"{key}"}}]}}"#);
        ServiceKeys::parse(&answer).expect("service keys")
    }

    /// Signs the key of a player, as the service does.
    pub fn vouch(&self, uuid: &[u8; 16], expires_at: i64, key: &[u8]) -> Vec<u8> {
        let digest = Sha1::new()
            .chain_update(uuid)
            .chain_update(expires_at.to_be_bytes())
            .chain_update(key)
            .finalize();
        self.0
            .sign(Pkcs1v15Sign::new::<Sha1>(), &digest)
            .expect("signature")
    }

    /// Signs a message, as a client does.
    pub fn sign(&self, message: &SignedBody) -> Signature {
        let digest = Sha256::digest(message.bytes());
        let signature = self
            .0
            .sign(Pkcs1v15Sign::new::<Sha256>(), &digest)
            .expect("signature");
        Arc::new(signature.try_into().expect("length"))
    }
}

fn hex(text: &str) -> [u8; 16] {
    let byte = |at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex");
    std::array::from_fn(|at| byte(at * 2))
}

#[test]
fn what_the_official_server_accepted_is_accepted() {
    let sample: Value = serde_json::from_str(include_str!("accepted.json")).expect("sample");
    let bytes = |value: &Value| {
        BASE64
            .decode(value.as_str().expect("text"))
            .expect("base64")
    };
    let signature = |value: &Value| Signature::new(bytes(value).try_into().expect("length"));
    let answer = serde_json::json!({
        "playerCertificateKeys": [{ "publicKey": sample["service_key"] }]
    });
    let service = ServiceKeys::parse(&answer.to_string()).expect("service");
    let player = hex(sample["player"].as_str().expect("player"));
    let expires_at = sample["expires_at"].as_i64().expect("end");
    let key = bytes(&sample["player_key"]);
    let vouched = bytes(&sample["key_signature"]);
    assert!(service.vouch_for(&player, expires_at, &key, &vouched));
    // Not for another player, another end or another key.
    assert!(!service.vouch_for(&[1; 16], expires_at, &key, &vouched));
    assert!(!service.vouch_for(&player, expires_at + 1, &key, &vouched));
    assert!(!service.vouch_for(&player, expires_at, &key[1..], &vouched));
    assert!(!service.vouch_for(&player, expires_at, &key, &vouched[1..]));

    let key = PlayerKey::from_der(&key).expect("player key");
    let message = &sample["message"];
    let number = |name: &str| message[name].as_i64().expect("number");
    let seen: Vec<_> = message["seen"]
        .as_array()
        .expect("seen")
        .iter()
        .map(signature)
        .collect();
    let session_id = hex(sample["session"].as_str().expect("session"));
    let body = SignedBody {
        sender: &player,
        session_id: &session_id,
        index: number("index") as i32,
        salt: number("salt"),
        timestamp: number("timestamp"),
        text: message["text"].as_str().expect("text"),
        seen: &seen,
    };
    let signed = signature(&message["signature"]);
    assert!(key.signed(&body.bytes(), &signed));
    for changed in [
        SignedBody {
            sender: &[1; 16],
            ..body
        },
        SignedBody {
            session_id: &[1; 16],
            ..body
        },
        SignedBody { index: 0, ..body },
        SignedBody { salt: 3, ..body },
        SignedBody {
            timestamp: body.timestamp + 1000,
            ..body
        },
        SignedBody {
            text: "hello world",
            ..body
        },
        SignedBody { seen: &[], ..body },
    ] {
        assert!(!key.signed(&changed.bytes(), &signed), "{changed:?}");
    }
}

#[test]
fn unusable_answers_and_keys_are_none() {
    for answer in [
        "",
        "{}",
        r#"{"playerCertificateKeys":[]}"#,
        r#"{"playerCertificateKeys":[{"publicKey":"nonsense"}]}"#,
        r#"{"playerCertificateKeys":[{"publicKey":5}]}"#,
    ] {
        assert_eq!(ServiceKeys::parse(answer), None, "{answer}");
    }
    assert!(PlayerKey::from_der(b"nonsense").is_none());
    let short = rsa::PrivateKey::new(&mut getrandom::SysRng, 1024).expect("key");
    assert!(PlayerKey::from_der(&TestKey(short).der()).is_none());
}
