//! Unit tests for command parsing.
//!
//! Why: the help text and what is accepted have to agree.

use super::*;
use crate::commands::Coordinate;

#[test]
fn simple_commands_parse_with_or_without_a_slash() {
    assert_eq!(parse("/help"), Ok(Command::Help));
    assert_eq!(parse("list"), Ok(Command::List));
    assert_eq!(parse("stop"), Ok(Command::Stop));
    assert_eq!(
        parse("say hello  world"),
        Ok(Command::Say("hello  world".to_owned()))
    );
    assert!(parse("say").is_err());
    assert_eq!(
        parse("frobnicate").unwrap_err(),
        "Unknown command: frobnicate"
    );
    assert!(parse("list extra").unwrap_err().starts_with("Usage: /list"));
}

/// A command that is not in the table can be run by nobody.
#[test]
fn every_usage_line_parses_to_a_command_of_that_table_row() {
    let examples = [
        "help",
        "version",
        "list",
        "say hi",
        "gamemode creative",
        "tp 1 2 3",
        "give Steve stone",
        "time set day",
        "difficulty",
        "summon cow",
        "kick Steve",
        "ban Steve",
        "pardon Steve",
        "ban-ip 10.0.0.7 being rude",
        "pardon-ip 10.0.0.7",
        "banlist",
        "whitelist on",
        "op Steve",
        "deop Steve",
        "stop",
    ];
    assert_eq!(examples.len(), COMMANDS.len());
    for (example, (name, level, _)) in examples.iter().zip(COMMANDS) {
        let command = parse(example).unwrap_or_else(|text| panic!("{example}: {text}"));
        assert_eq!(command.name(), name);
        assert_eq!(required_level(command.name()), Some(level));
    }
}

#[test]
fn gamemode_accepts_names_and_ids_and_an_optional_target() {
    assert_eq!(
        parse("gamemode creative"),
        Ok(Command::GameMode {
            mode: GameMode::Creative,
            target: None
        })
    );
    assert_eq!(
        parse("gamemode 3 Alex"),
        Ok(Command::GameMode {
            mode: GameMode::Spectator,
            target: Some(TargetSelector::Named("Alex".to_owned()))
        })
    );
    assert!(parse("gamemode god").is_err());
}

#[test]
fn teleport_takes_positions_players_and_targets() {
    assert_eq!(
        parse("tp 1 ~2 -3.5"),
        Ok(Command::Teleport {
            targets: None,
            destination: Destination::Position(Coordinates3 {
                x: Coordinate::Absolute(1.0),
                y: Coordinate::Relative(2.0),
                z: Coordinate::Absolute(-3.5),
            }),
        })
    );
    assert_eq!(
        parse("teleport @a Steve"),
        Ok(Command::Teleport {
            targets: Some(TargetSelector::AllPlayers),
            destination: Destination::Player(TargetSelector::Named("Steve".to_owned())),
        })
    );
    assert!(parse("tp ^ ^ ^1").is_err(), "local coordinates are refused");
}

#[test]
fn give_namespaces_items_and_bounds_counts() {
    assert_eq!(
        parse("give @s stone 32"),
        Ok(Command::Give {
            targets: TargetSelector::Self_,
            item: "minecraft:stone".to_owned(),
            count: 32,
        })
    );
    assert!(parse("give @s stone 0").is_err());
    assert!(parse(&format!("give @s stone {}", MAX_GIVE_COUNT + 1)).is_err());
}

#[test]
fn time_accepts_named_times_and_units() {
    assert_eq!(
        parse("time set noon"),
        Ok(Command::Time(TimeAction::Set(TIME_NOON)))
    );
    assert_eq!(
        parse("time add 2d"),
        Ok(Command::Time(TimeAction::Add(2 * TICKS_PER_DAY)))
    );
    assert_eq!(parse("time add 3s"), Ok(Command::Time(TimeAction::Add(60))));
    assert_eq!(
        parse("time query gametime"),
        Ok(Command::Time(TimeAction::Query(TimeQuery::GameTime)))
    );
    assert!(parse("time add noon").is_err(), "named times only for set");
    assert!(parse("time set -5").is_err());
}

#[test]
fn kick_op_and_deop_name_players() {
    assert_eq!(
        parse("kick Bob being rude"),
        Ok(Command::Kick {
            target: TargetSelector::Named("Bob".to_owned()),
            reason: Some("being rude".to_owned()),
        })
    );
    assert_eq!(parse("op Alex"), Ok(Command::Op("Alex".to_owned())));
    assert!(parse("op @a").is_err());
    assert_eq!(parse("deop Alex"), Ok(Command::Deop("Alex".to_owned())));
}

#[test]
fn levels_follow_the_vanilla_command_pages() {
    assert_eq!(required_level("help"), Some(0));
    assert_eq!(required_level("teleport"), Some(2));
    assert_eq!(required_level("kick"), Some(3));
    assert_eq!(required_level("stop"), Some(4));
    assert_eq!(required_level("nope"), None);
}

#[test]
fn every_command_has_the_level_listed_for_its_name() {
    let lines = [
        "help",
        "ver",
        "list",
        "say hi",
        "gamemode creative",
        "teleport 1 2 3",
        "give @s stone",
        "time query day",
        "difficulty hard",
        "summon cow 1 64 2",
        "kick Alex",
        "ban Alex griefing",
        "pardon Alex",
        "ban-ip Alex",
        "pardon-ip 10.0.0.7",
        "banlist players",
        "whitelist add Alex",
        "op Alex",
        "deop Alex",
        "stop",
    ];
    let names: Vec<&str> = lines
        .iter()
        .map(|line| parse(line).expect(line).name())
        .collect();
    let listed: Vec<&str> = COMMANDS.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(names, listed);
}

#[test]
fn the_ban_list_is_shown_whole_or_by_kind() {
    for (line, kind) in [
        ("banlist", BanKind::All),
        ("banlist players", BanKind::Players),
        ("banlist ips", BanKind::Addresses),
    ] {
        assert_eq!(parse(line), Ok(Command::BanList(kind)));
    }
    assert!(parse("banlist everything").is_err());
}
