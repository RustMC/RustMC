//! How much a player may write in a short time.
//!
//! Why: one player who floods the chat, or runs commands without a pause,
//! must not drown out everybody else or keep the server busy.
//! Done: one count for chat and one for commands, with the costs and limits of
//! the official server.
//!
//! Sources: measured on the official 26.3 server, `docs/provenance/chat.md`.

/// Points one message or command adds; one goes away every tick.
const COST: u32 = 20;
const TICKS_PER_SECOND: u32 = 20;

/// What a player wrote lately.
#[derive(Debug, Clone, Copy, Default)]
pub struct SpamCount(u32);

impl SpamCount {
    /// Counts one more message. `false`: that was too much for a limit of
    /// `seconds`; 0 or less is no limit.
    pub fn allows(&mut self, seconds: i32) -> bool {
        self.0 = self.0.saturating_add(COST);
        match u32::try_from(seconds) {
            Ok(seconds) if seconds > 0 => self.0 < seconds.saturating_mul(TICKS_PER_SECOND),
            _ => true,
        }
    }

    pub fn tick(&mut self) {
        self.0 = self.0.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use super::SpamCount;

    /// The number of the message that is too much, if one of the first 200 is.
    fn too_much_at(seconds: i32, ticks_between: u32) -> Option<u32> {
        let mut count = SpamCount::default();
        (1..=200).find(|_| {
            let allowed = count.allows(seconds);
            (0..ticks_between).for_each(|_| count.tick());
            !allowed
        })
    }

    #[test]
    fn a_player_is_stopped_at_the_same_message_as_on_the_official_server() {
        assert_eq!(too_much_at(10, 0), Some(10));
        assert_eq!(too_much_at(10, 1), Some(11));
        assert_eq!(too_much_at(10, 5), Some(13));
        assert_eq!(too_much_at(10, 10), Some(19));
        assert_eq!(too_much_at(10, 20), None);
        assert_eq!(too_much_at(2, 1), Some(3));
        assert_eq!(too_much_at(1, 1), Some(1));
        assert_eq!(too_much_at(0, 0), None);
        assert_eq!(too_much_at(-1, 0), None);
        assert_eq!(too_much_at(i32::MAX, 0), None);
    }
}
