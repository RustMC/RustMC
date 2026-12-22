//! Commands about players who are away, in online mode: the account is looked
//! up first, and nothing changes unless it was found.
//!
//! Why: banning or promoting the wrong account cannot be made good.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use super::super::falling::tests::test_game;
use super::super::{Event, Game, Sender};
use crate::net::identity::GameProfile;
use crate::net::session_server::{SessionVerifier, VerifyError};
use crate::server::config::ServerConfig;
use crate::server::profiles::Profiles;

const AWAY: [u8; 16] = [9; 16];

/// Knows one account, `Away`; asking for `Broken` fails.
struct OneAccount;

impl SessionVerifier for OneAccount {
    fn has_joined(&self, _: &str, _: &str) -> Result<Option<GameProfile>, VerifyError> {
        Ok(None)
    }

    fn account_named(&self, name: &str) -> Result<Option<GameProfile>, VerifyError> {
        if name == "Broken" {
            return Err(VerifyError::Unavailable("no route".to_owned()));
        }
        Ok(name.eq_ignore_ascii_case("away").then(|| GameProfile {
            uuid: AWAY,
            name: "Away".to_owned(),
            properties: Vec::new(),
        }))
    }
}

fn online_game() -> (Game, Receiver<Event>, std::path::PathBuf) {
    let (mut game, dir) = test_game(&[]);
    game.config = Arc::new(ServerConfig {
        online_mode: true,
        ..(*game.config).clone()
    });
    let (events, answers) = sync_channel(4);
    game.profiles = Profiles::spawn(Arc::new(OneAccount), events).expect("lookup thread");
    (game, answers, dir)
}

/// Runs a console command that has to wait for one lookup.
fn run_after_lookup(game: &mut Game, answers: &Receiver<Event>, line: &str) {
    game.run_command(Sender::Console, line);
    let answer = answers
        .recv_timeout(Duration::from_secs(10))
        .expect("the name is looked up");
    game.handle(answer);
}

#[test]
fn players_who_are_away_get_their_real_account() {
    let (mut game, answers, dir) = online_game();
    run_after_lookup(&mut game, &answers, "ban aWAY spam");
    // The answer is remembered: these need no second lookup.
    game.run_command(Sender::Console, "whitelist add away");
    game.run_command(Sender::Console, "op away");
    assert!(answers.try_recv().is_err());
    game.access.read(|access| {
        assert_eq!(access.banned_uuid("Away"), Some(AWAY));
        assert_eq!(access.whitelisted_uuid("Away"), Some(AWAY));
    });
    assert_eq!(game.ops.uuid_of("Away"), Some(AWAY));

    // What is on a list is found there, without a lookup.
    game.profiles = Profiles::unanswered();
    game.run_command(Sender::Console, "pardon away");
    game.run_command(Sender::Console, "whitelist remove away");
    game.run_command(Sender::Console, "deop away");
    game.access.read(|access| {
        assert_eq!(access.banned_uuid("Away"), None);
        assert_eq!(access.whitelisted_uuid("Away"), None);
    });
    assert_eq!(game.ops.uuid_of("Away"), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unknown_players_and_failed_lookups_change_nothing() {
    let (mut game, answers, dir) = online_game();
    for name in ["Nobody", "Broken"] {
        for command in ["ban", "whitelist add", "op"] {
            run_after_lookup(&mut game, &answers, &format!("{command} {name}"));
        }
        game.access.read(|access| {
            assert_eq!(access.banned_uuid(name), None);
            assert_eq!(access.whitelisted_uuid(name), None);
        });
        assert_eq!(game.ops.uuid_of(name), None);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The sender can lose permission, or leave, while Mojang is asked.
#[test]
fn permission_is_checked_again_when_the_answer_arrives() {
    let (mut game, answers, dir) = online_game();
    game.run_command(Sender::Console, "ban Away");
    let Ok(Event::ProfileLookedUp(mut answer)) = answers.recv_timeout(Duration::from_secs(10))
    else {
        panic!("the name is looked up");
    };
    answer.request.sender = Sender::Player(77);
    game.handle(Event::ProfileLookedUp(answer));
    assert_eq!(game.access.read(|access| access.banned_uuid("Away")), None);
    let _ = std::fs::remove_dir_all(dir);
}
