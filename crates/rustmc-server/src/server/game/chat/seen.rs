//! Which signed messages a player has been sent and says to have seen.
//!
//! Why: a signature also covers the messages its writer saw before, so that
//! nobody can show an answer without what it answers. That only works if the
//! server knows what a player can have seen, and refuses any other claim.
//! Done: the window of the last 20 messages, the claims and their checksum, and
//! the limit of messages that wait for an answer.
//!
//! Sources: minecraft.wiki `Java Edition protocol/Packets` (revision 3944637,
//! Acknowledge Message); every rule tried on the official 26.3 server,
//! `docs/provenance/chat.md`.

use std::collections::VecDeque;

use crate::protocol::chat::{LastSeenUpdate, Signature};

/// Messages a player can claim to have seen: the last ones they got.
const WINDOW: usize = 20;
/// Messages kept before a player who never answers is disconnected.
const MAX_KEPT: usize = 4096;

/// A claim no real client makes.
#[derive(Debug, PartialEq, Eq)]
pub struct FalseClaim;

#[derive(Debug, Clone)]
struct Sent {
    signature: Signature,
    /// The player confirmed that they saw it.
    confirmed: bool,
}

/// The signed messages one player was sent. `None` is a place without a
/// message, or one they said they did not see.
#[derive(Debug, Clone)]
pub struct SeenMessages(VecDeque<Option<Sent>>);

impl Default for SeenMessages {
    fn default() -> Self {
        Self(VecDeque::from(vec![None; WINDOW]))
    }
}

impl SeenMessages {
    /// Adds a message that was sent. `false`: too many wait for an answer.
    pub fn sent(&mut self, signature: Signature) -> bool {
        self.0.push_back(Some(Sent {
            signature,
            confirmed: false,
        }));
        self.0.len() <= MAX_KEPT
    }

    /// The player got `count` more messages.
    pub fn move_on(&mut self, count: u32) -> Result<(), FalseClaim> {
        let count = usize::try_from(count).map_err(|_| FalseClaim)?;
        if count > self.0.len() - WINDOW {
            return Err(FalseClaim);
        }
        self.0.drain(..count);
        Ok(())
    }

    /// Takes what came with a message of theirs and returns the messages they
    /// have seen, oldest first.
    pub fn claim(&mut self, update: &LastSeenUpdate) -> Result<Vec<Signature>, FalseClaim> {
        self.move_on(update.message_count)?;
        let mut seen = Vec::with_capacity(WINDOW);
        for (place, entry) in self.0.iter_mut().take(WINDOW).enumerate() {
            let claimed = update.acknowledged[place / 8] >> (place % 8) & 1 == 1;
            match entry {
                Some(sent) if claimed => {
                    sent.confirmed = true;
                    seen.push(Signature::clone(&sent.signature));
                }
                // Seen before, so it cannot be unseen now.
                Some(sent) if sent.confirmed => return Err(FalseClaim),
                None if claimed => return Err(FalseClaim),
                _ => *entry = None,
            }
        }
        // 0 means that the client did not work it out.
        if update.checksum != 0 && update.checksum != checksum(&seen) {
            return Err(FalseClaim);
        }
        Ok(seen)
    }
}

/// The checksum over the signatures, which is never 0.
fn checksum(seen: &[Signature]) -> u8 {
    let mix = |sum: i32, value: i32| sum.wrapping_mul(31).wrapping_add(value);
    let sum = seen.iter().fold(1, |sum, signature| {
        let one = signature
            .iter()
            .fold(1, |sum, byte| mix(sum, i32::from(byte.cast_signed())));
        mix(sum, one)
    });
    match sum.to_le_bytes()[0] {
        0 => 1,
        low => low,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn signature(byte: u8) -> Signature {
        Arc::new([byte; crate::protocol::chat::SIGNATURE_LENGTH])
    }

    /// `count` more messages, and the places from the newest that were seen.
    fn update(count: u32, from_newest: &[usize]) -> LastSeenUpdate {
        let mut acknowledged = [0; 3];
        for back in from_newest {
            let place = WINDOW - 1 - back;
            acknowledged[place / 8] |= 1 << (place % 8);
        }
        LastSeenUpdate {
            message_count: count,
            acknowledged,
            checksum: 0,
        }
    }

    fn three_sent() -> SeenMessages {
        let mut messages = SeenMessages::default();
        for byte in 1..=3 {
            assert!(messages.sent(signature(byte)));
        }
        messages
    }

    #[test]
    fn seen_messages_come_back_oldest_first() {
        let mut messages = three_sent();
        let seen = messages.claim(&update(3, &[0, 2])).expect("claim");
        assert_eq!(seen, [signature(1), signature(3)]);
        // They keep being named until twenty newer ones came.
        let seen = messages.claim(&update(0, &[0, 2])).expect("again");
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn claims_a_real_client_never_makes_are_refused() {
        for (what, first, then) in [
            ("more than were sent", None, update(4, &[])),
            ("a negative number", None, update(u32::MAX, &[])),
            ("a place without a message", None, update(3, &[3])),
            (
                "one not seen before",
                Some(update(3, &[0])),
                update(0, &[0, 1]),
            ),
            (
                "one seen before left out",
                Some(update(3, &[0, 1])),
                update(0, &[0]),
            ),
        ] {
            let mut messages = three_sent();
            if let Some(first) = first {
                messages.claim(&first).expect(what);
            }
            assert_eq!(messages.claim(&then), Err(FalseClaim), "{what}");
        }
    }

    #[test]
    fn a_wrong_checksum_is_refused_and_none_is_not() {
        let mut right = update(3, &[0]);
        right.checksum = checksum(&[signature(3)]);
        assert!(three_sent().claim(&right).is_ok());
        let mut wrong = right;
        wrong.checksum = right.checksum.wrapping_add(1).max(1);
        assert_eq!(three_sent().claim(&wrong), Err(FalseClaim));
        // Of no messages at all it is 1, as on the official server.
        assert_eq!(checksum(&[]), 1);
    }

    #[test]
    fn a_player_who_never_answers_is_stopped_at_the_official_message() {
        let mut messages = SeenMessages::default();
        let one = signature(1);
        let stopped = (1..).find(|_| !messages.sent(Arc::clone(&one)));
        assert_eq!(stopped, Some(4077));
    }
}
