//! Small bounded queue of block actions that run at a later game tick.
//!
//! Why: pressed buttons release after a fixed number of ticks (20 for stone,
//! 30 for wood), and the queue must stay bounded so players cannot grow it
//! without limit.
//! Done: scheduling `(pos, action)` for a future tick with deduplication per
//! `(pos, action)`, extracting due entries in tick order, and enforcing a hard
//! capacity limit.
//! Not done: persisting pending button releases across a server restart; fluid
//! or redstone tick queues (handled elsewhere).
//!
//! Sources: RustMC internal design; button durations checked against the
//! official Java 26.3 server (docs/PROVENANCE.md).

/// Maximum number of pending scheduled actions held at once; RustMC policy.
pub const MAX_PENDING: usize = 4_096;

/// One delayed block action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// Release a pressed button back to `powered=false`.
    ReleaseButton,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    at: u64,
    pos: (i32, i32, i32),
    action: Action,
}

/// Bounded list of pending delayed block actions.
#[derive(Debug)]
pub(super) struct Later {
    entries: Vec<Entry>,
    limit: usize,
}

impl Default for Later {
    fn default() -> Self {
        Self::with_limit(MAX_PENDING)
    }
}

impl Later {
    /// Creates an empty queue that accepts at most `limit` entries.
    pub(super) fn with_limit(limit: usize) -> Self {
        Self {
            entries: Vec::new(),
            limit,
        }
    }

    /// Schedules `action` at `pos` for tick `at`. Replaces any pending entry
    /// for the same `(pos, action)`. Returns `false` if the queue is full.
    pub(super) fn schedule(&mut self, at: u64, pos: (i32, i32, i32), action: Action) -> bool {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|entry| entry.pos == pos && entry.action == action)
        {
            existing.at = at;
            return true;
        }
        if self.entries.len() >= self.limit {
            return false;
        }
        self.entries.push(Entry { at, pos, action });
        true
    }

    /// Removes and returns all entries due at or before `tick`, ordered by
    /// scheduled tick.
    pub(super) fn take_due(&mut self, tick: u64) -> Vec<((i32, i32, i32), Action)> {
        let mut due = Vec::new();
        let mut i = 0;
        while i < self.entries.len() {
            if self.entries[i].at <= tick {
                due.push(self.entries.swap_remove(i));
            } else {
                i += 1;
            }
        }
        due.sort_by_key(|entry| entry.at);
        due.into_iter()
            .map(|entry| (entry.pos, entry.action))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_fire_only_at_or_after_their_scheduled_tick() {
        let mut later = Later::default();
        assert!(later.schedule(30, (1, 64, 2), Action::ReleaseButton));
        assert!(later.schedule(20, (3, 64, 4), Action::ReleaseButton));
        assert!(later.take_due(19).is_empty());
        assert_eq!(
            later.take_due(20),
            vec![((3, 64, 4), Action::ReleaseButton)]
        );
        assert!(later.take_due(29).is_empty());
        assert_eq!(
            later.take_due(30),
            vec![((1, 64, 2), Action::ReleaseButton)]
        );
        assert!(later.take_due(35).is_empty());
    }

    #[test]
    fn replacing_same_position_updates_tick_without_growing() {
        let mut later = Later::with_limit(1);
        assert!(later.schedule(20, (0, 64, 0), Action::ReleaseButton));
        assert!(!later.schedule(25, (1, 64, 0), Action::ReleaseButton));
        assert!(later.schedule(35, (0, 64, 0), Action::ReleaseButton));
        assert!(later.take_due(20).is_empty());
        assert_eq!(
            later.take_due(35),
            vec![((0, 64, 0), Action::ReleaseButton)]
        );
    }

    #[test]
    fn capacity_limit_drops_excess_entries() {
        let mut later = Later::with_limit(2);
        assert!(later.schedule(10, (0, 64, 0), Action::ReleaseButton));
        assert!(later.schedule(15, (1, 64, 0), Action::ReleaseButton));
        assert!(!later.schedule(12, (2, 64, 0), Action::ReleaseButton));
        assert_eq!(
            later.take_due(20),
            vec![
                ((0, 64, 0), Action::ReleaseButton),
                ((1, 64, 0), Action::ReleaseButton),
            ]
        );
    }
}
