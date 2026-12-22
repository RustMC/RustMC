//! How much a player may move: one move a tick, not too far, and no hovering.
//!
//! Why: the client decides where its player is, so a changed client could
//! cross the world in seconds or stay in the air.
//! Done: the limits of the official server for all three.
//! TODO: the `allow-flight` setting; gliding, once elytra work.
//!
//! Sources: moves sent to the official 26.3 server
//! (docs/provenance/movement-checks.md).

/// Blocks a player may move for each move that arrives in one server tick.
const REACH: f64 = 10.0;
/// With more moves than this in one server tick they count as a single one.
const MOVES_COUNTED: u32 = 5;
/// Ticks in the air before a player is disconnected.
const HOVER_TICKS: u32 = 80;
/// Sinking less than this in one move is hovering.
const LEAST_SINK: f64 = 0.031_25;

/// What a player's moves are measured by.
#[derive(Debug, Clone, Default)]
pub struct Pace {
    /// Where the player was when the server tick began.
    origin: [f64; 3],
    /// Moves since then.
    moves: u32,
    /// A move came since the client last ended a tick.
    moved: bool,
    hovering: bool,
    hover_ticks: u32,
}

impl Pace {
    /// Starts anew at `position`, after a teleport. Time in the air counts on:
    /// a client could otherwise ask to be sent back again and again to hover.
    pub fn restart(&mut self, position: [f64; 3]) {
        self.origin = position;
        self.moves = 0;
        self.moved = false;
    }

    /// The client ended one of its ticks.
    pub fn client_tick(&mut self) {
        self.moved = false;
    }

    /// Notes a change of position; `false` if the client already sent one in
    /// this tick of its own, which no real client does.
    pub fn takes_move(&mut self) -> bool {
        !std::mem::replace(&mut self.moved, true)
    }

    /// Whether `to` is too far away for the moves of this server tick.
    pub fn is_too_far(&mut self, to: [f64; 3]) -> bool {
        self.moves += 1;
        let counted = if self.moves > MOVES_COUNTED {
            1
        } else {
            self.moves
        };
        let far: f64 = (0..3)
            .map(|axis| (to[axis] - self.origin[axis]).powi(2))
            .sum();
        far > REACH * REACH * f64::from(counted)
    }

    /// Notes a move that went `rise` up, with or without something `near` that
    /// can hold a player.
    pub fn note_height(&mut self, rise: f64, near: bool) {
        self.hovering = rise >= -LEAST_SINK && !near;
    }

    /// Ends a server tick at `position`; `true` if the player has been hovering
    /// for too long. `exempt` players may stay in the air.
    pub fn server_tick(&mut self, position: [f64; 3], exempt: bool) -> bool {
        self.origin = position;
        self.moves = 0;
        if exempt || !self.hovering {
            self.hover_ticks = 0;
            return false;
        }
        self.hover_ticks += 1;
        self.hover_ticks > HOVER_TICKS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `count` moves of `step` in one server tick: which one is refused.
    fn refused(count: u32, step: f64) -> Option<u32> {
        let mut pace = Pace::default();
        (1..=count).find(|n| pace.is_too_far([step * f64::from(*n), 0.0, 0.0]))
    }

    #[test]
    fn distances_are_refused_as_on_the_official_server() {
        for (count, step, at) in [
            (1, 10.0, None),
            (1, 10.1, Some(1)),
            (2, 6.0, None),
            (3, 6.0, Some(3)),
            (5, 4.0, None),
            (5, 5.0, Some(5)),
            (6, 3.0, Some(6)),
            (10, 1.0, None),
            (10, 2.0, Some(6)),
        ] {
            assert_eq!(refused(count, step), at, "{count} moves of {step}");
        }
    }

    #[test]
    fn a_client_moves_once_a_tick() {
        let mut pace = Pace::default();
        assert!(pace.takes_move());
        assert!(!pace.takes_move());
        pace.client_tick();
        assert!(pace.takes_move());
    }

    /// Ticks until a player who changes height by `rise` is disconnected.
    fn hovers(rise: f64, near: bool, exempt: bool) -> Option<u32> {
        let mut pace = Pace::default();
        (1..=200).find(|_| {
            pace.note_height(rise, near);
            pace.server_tick([0.0; 3], exempt)
        })
    }

    #[test]
    fn hovering_is_noticed_after_four_seconds() {
        assert_eq!(hovers(0.0, false, false), Some(81));
        assert_eq!(hovers(0.05, false, false), Some(81));
        assert_eq!(hovers(-0.03, false, false), Some(81));
        assert_eq!(hovers(-0.05, false, false), None);
        assert_eq!(hovers(0.0, true, false), None);
        assert_eq!(hovers(0.0, false, true), None);
    }

    #[test]
    fn being_sent_back_does_not_reset_the_time_in_the_air() {
        let mut pace = Pace::default();
        pace.note_height(0.0, false);
        let kicked = (1..=200).find(|_| {
            pace.restart([0.0; 3]);
            pace.server_tick([0.0; 3], false)
        });
        assert_eq!(kicked, Some(81));
    }
}
