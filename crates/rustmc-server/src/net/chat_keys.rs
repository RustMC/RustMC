//! The keys behind signed chat: those of the account service and those of
//! players.
//!
//! Why: a signature shows other players that a message really is from the
//! account it names. The server checks it first, so that nobody can pass off a
//! message, or a key, as somebody else's.
//! Done: reading the public keys of the service, checking the key of a player
//! against them and a message against that key.
//!
//! Sources: minecraft.wiki `Mojang API` (revision 3933415), "Get Mojang public
//! keys", and `Java Edition protocol/Chat` (revision 3624820); checked with the
//! official 26.3 server, `docs/provenance/chat.md`.

use rsa::pkcs1v15::Pkcs1v15Sign;
use rsa::pkcs8::DecodePublicKey;
use rsa::traits::PublicKeyParts;
use serde_json::Value;
use sha1::{Digest, Sha1};
use sha2::Sha256;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Bytes of a chat signature, and so of the key that made it.
pub const SIGNATURE_BYTES: usize = 256;
/// Keys of the service taken from one answer.
const MAX_SERVICE_KEYS: usize = 16;

/// The keys the account service signs the keys of players with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceKeys(Vec<rsa::PublicKey>);

impl ServiceKeys {
    /// Reads the answer of the service. `None` when it names no usable key.
    pub fn parse(body: &str) -> Option<Self> {
        let answer: Value = serde_json::from_str(body).ok()?;
        let keys: Vec<_> = answer["playerCertificateKeys"]
            .as_array()?
            .iter()
            .take(MAX_SERVICE_KEYS)
            .filter_map(|entry| BASE64.decode(entry["publicKey"].as_str()?).ok())
            .filter_map(|der| rsa::PublicKey::from_public_key_der(&der).ok())
            .collect();
        (!keys.is_empty()).then_some(Self(keys))
    }

    /// Whether the service gave this key to the account `uuid`, up to
    /// `expires_at` (in milliseconds since 1970).
    pub fn vouch_for(
        &self,
        uuid: &[u8; 16],
        expires_at: i64,
        key_der: &[u8],
        signature: &[u8],
    ) -> bool {
        let digest = Sha1::new()
            .chain_update(uuid)
            .chain_update(expires_at.to_be_bytes())
            .chain_update(key_der)
            .finalize();
        self.0.iter().any(|key| {
            key.verify(Pkcs1v15Sign::new::<Sha1>(), &digest, signature)
                .is_ok()
        })
    }
}

/// The public key a player signs chat with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerKey(rsa::PublicKey);

impl PlayerKey {
    /// Reads a key. `None` for anything whose signatures would not have
    /// [`SIGNATURE_BYTES`], which is all the packets have room for.
    pub fn from_der(der: &[u8]) -> Option<Self> {
        rsa::PublicKey::from_public_key_der(der)
            .ok()
            .filter(|key| key.size() == SIGNATURE_BYTES)
            .map(Self)
    }

    pub fn signed(&self, message: &[u8], signature: &[u8; SIGNATURE_BYTES]) -> bool {
        self.0
            .verify(
                Pkcs1v15Sign::new::<Sha256>(),
                &Sha256::digest(message),
                signature,
            )
            .is_ok()
    }
}

#[cfg(test)]
pub mod tests;
