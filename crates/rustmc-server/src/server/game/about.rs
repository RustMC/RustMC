//! What `/version` shows: the build, the game version and how the server is
//! doing right now.
//!
//! Why: "which version is this and is it keeping up" is the first question
//! when something looks wrong, and bug reports need the exact commit.
//! Done: seven lines, coloured for players and plain for the console.
//! Not done: telling whether a newer release exists (the server makes no
//! requests of its own for that).
//!
//! Sources: none from the game; `version` is RustMC's own command.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::chat::{Sender, system_component};
use super::{Game, TICKS_PER_SECOND};
use crate::chunk_adapter::SUPPORTED_VERSION;
use crate::discovery_java::PROTOCOL;
use crate::protocol::chat::{ChatColor, ChatComponent};
use crate::server::connection::Outgoing;
use crate::server::log;

/// Where the code and the issue list are.
const SOURCE: &str = "github.com/RustMC/RustMC";
/// Ticks the measured speed covers: five seconds.
const RECENT_TICKS: usize = 100;
/// Ticks per second from which the speed counts as full, and as acceptable.
const FULL_SPEED: f64 = 19.5;
const FAIR_SPEED: f64 = 15.0;

/// When the last ticks started and how long each took.
#[derive(Debug, Default)]
pub(super) struct RecentTicks(VecDeque<(Instant, Duration)>);

impl RecentTicks {
    pub(super) fn record(&mut self, started: Instant, took: Duration) {
        if self.0.len() == RECENT_TICKS {
            self.0.pop_front();
        }
        self.0.push_back((started, took));
    }

    /// Ticks per second and mean milliseconds per tick, once two have run.
    fn speed(&self) -> Option<(f64, f64)> {
        let (first, last) = (self.0.front()?.0, self.0.back()?.0);
        let span = (last - first).as_secs_f64();
        if span == 0.0 {
            return None;
        }
        let per_second = (self.0.len() - 1) as f64 / span;
        let took: Duration = self.0.iter().map(|(_, took)| *took).sum();
        let mean = took.as_secs_f64() * 1_000.0 / self.0.len() as f64;
        Some((per_second.min(TICKS_PER_SECOND as f64), mean))
    }
}

/// A duration in its two largest units, such as `2 h 5 min`.
fn spoken(time: Duration) -> String {
    let seconds = time.as_secs();
    let (minutes, hours, days) = (seconds / 60, seconds / 3_600, seconds / 86_400);
    if days > 0 {
        format!("{days} d {} h", hours % 24)
    } else if hours > 0 {
        format!("{hours} h {} min", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes} min {} s", seconds % 60)
    } else {
        format!("{seconds} s")
    }
}

/// `label: value`, with the label in gray.
fn line(label: &str, value: impl Into<String>, color: ChatColor) -> ChatComponent {
    ChatComponent::colored(format!("{label}: "), ChatColor::Gray)
        .add_extra(ChatComponent::colored(value, color))
}

impl Game {
    /// Answers `/version`.
    pub(super) fn show_version(&self, sender: Sender) {
        for line in self.about() {
            match sender {
                Sender::Console => {
                    log::event("console_reply", &[("text", &line.to_plain_text())]);
                }
                Sender::Player(id) => {
                    if let Some(player) = self.players.get(&id)
                        && let Some(packet) = system_component(line)
                    {
                        player.handle.send(Outgoing::Packet(packet));
                    }
                }
            }
        }
    }

    fn about(&self) -> [ChatComponent; 7] {
        let title = ChatComponent::colored("RustMC", ChatColor::Red)
            .with_bold(true)
            .add_extra(
                ChatComponent::colored(format!(" {}", env!("CARGO_PKG_VERSION")), ChatColor::White)
                    .with_bold(false),
            )
            .add_extra(
                ChatComponent::colored(", a Minecraft server written in Rust", ChatColor::Gray)
                    .with_bold(false),
            );
        let (speed, color) = match self.recent_ticks.speed() {
            None => ("measuring".to_owned(), ChatColor::Gray),
            Some((per_second, mean)) => (
                format!(
                    "{per_second:.1} of {TICKS_PER_SECOND} ticks per second, {mean:.2} ms each"
                ),
                if per_second >= FULL_SPEED {
                    ChatColor::Green
                } else if per_second >= FAIR_SPEED {
                    ChatColor::Yellow
                } else {
                    ChatColor::Red
                },
            ),
        };
        let kind = if cfg!(debug_assertions) {
            ", slow debug build"
        } else {
            ""
        };
        let (loaded, _) = self.store.stats();
        [
            title,
            line(
                "Game",
                format!("Minecraft Java {SUPPORTED_VERSION} (protocol {PROTOCOL})"),
                ChatColor::White,
            ),
            line(
                "Build",
                format!(
                    "{}{}, {} {}{kind}",
                    env!("RUSTMC_COMMIT"),
                    env!("RUSTMC_COMMIT_DATE"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ),
                ChatColor::Gold,
            ),
            line(
                "Running for",
                spoken(self.started.elapsed()),
                ChatColor::White,
            ),
            line("Speed", speed, color),
            line(
                "World",
                format!(
                    "{} of {} players, {loaded} chunks loaded",
                    self.players.len(),
                    self.config.max_players
                ),
                ChatColor::White,
            ),
            line("Code and issues", SOURCE, ChatColor::Aqua),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_given_in_their_two_largest_units() {
        for (seconds, expected) in [
            (0, "0 s"),
            (59, "59 s"),
            (61, "1 min 1 s"),
            (7_500, "2 h 5 min"),
            (90_000, "1 d 1 h"),
        ] {
            assert_eq!(spoken(Duration::from_secs(seconds)), expected);
        }
    }

    #[test]
    fn the_speed_is_measured_over_the_last_ticks_only() {
        let mut ticks = RecentTicks::default();
        assert_eq!(ticks.speed(), None);
        let start = Instant::now();
        let took = Duration::from_millis(4);
        // A slow minute that must be forgotten, then half speed.
        for second in 0..60 {
            ticks.record(start + Duration::from_secs(second), took);
        }
        let later = start + Duration::from_secs(60);
        for tick in 0..RECENT_TICKS as u32 {
            ticks.record(later + Duration::from_millis(100) * tick, took);
        }
        let (per_second, mean) = ticks.speed().expect("measured");
        assert!((per_second - 10.0).abs() < 1e-6, "{per_second}");
        assert!((mean - 4.0).abs() < 1e-6, "{mean}");
    }
}
