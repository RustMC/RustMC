//! Unit tests for `commands`: parsing of coordinates, selectors and arguments.
//!
//! Why: commands are typed by people, so odd input is normal.

use super::*;

#[test]
fn test_coordinate_parsing_absolute() {
    assert_eq!(Coordinate::parse("0").unwrap(), Coordinate::Absolute(0.0));
    assert_eq!(
        Coordinate::parse("10.5").unwrap(),
        Coordinate::Absolute(10.5)
    );
    assert_eq!(
        Coordinate::parse("-100.25").unwrap(),
        Coordinate::Absolute(-100.25)
    );
    assert_eq!(
        Coordinate::parse("+42.0").unwrap(),
        Coordinate::Absolute(42.0)
    );
    assert!(Coordinate::Absolute(10.0).is_absolute());
    assert!(!Coordinate::Absolute(10.0).is_relative());
    assert!(!Coordinate::Absolute(10.0).is_local());
}

#[test]
fn test_coordinate_parsing_relative() {
    assert_eq!(Coordinate::parse("~").unwrap(), Coordinate::Relative(0.0));
    assert_eq!(Coordinate::parse("~0").unwrap(), Coordinate::Relative(0.0));
    assert_eq!(
        Coordinate::parse("~1.5").unwrap(),
        Coordinate::Relative(1.5)
    );
    assert_eq!(
        Coordinate::parse("~-2.0").unwrap(),
        Coordinate::Relative(-2.0)
    );
    assert_eq!(
        Coordinate::parse("~+5.25").unwrap(),
        Coordinate::Relative(5.25)
    );
    assert!(Coordinate::Relative(0.0).is_relative());
    assert!(!Coordinate::Relative(0.0).is_absolute());
    assert!(!Coordinate::Relative(0.0).is_local());
}

#[test]
fn test_coordinate_parsing_local() {
    assert_eq!(Coordinate::parse("^").unwrap(), Coordinate::Local(0.0));
    assert_eq!(Coordinate::parse("^0").unwrap(), Coordinate::Local(0.0));
    assert_eq!(Coordinate::parse("^1.0").unwrap(), Coordinate::Local(1.0));
    assert_eq!(Coordinate::parse("^-3.5").unwrap(), Coordinate::Local(-3.5));
    assert_eq!(Coordinate::parse("^+2.0").unwrap(), Coordinate::Local(2.0));
    assert!(Coordinate::Local(0.0).is_local());
    assert!(!Coordinate::Local(0.0).is_relative());
    assert!(!Coordinate::Local(0.0).is_absolute());
}

#[test]
fn test_coordinate_parsing_invalid() {
    assert!(Coordinate::parse("").is_err());
    assert!(Coordinate::parse("   ").is_err());
    assert!(Coordinate::parse("~abc").is_err());
    assert!(Coordinate::parse("^xyz").is_err());
    assert!(Coordinate::parse("abc").is_err());
    assert!(Coordinate::parse("NaN").is_err());
    assert!(Coordinate::parse("Infinity").is_err());
    assert!(Coordinate::parse("-Infinity").is_err());
}

#[test]
fn test_coordinate_resolution() {
    let abs = Coordinate::Absolute(100.0);
    assert_eq!(abs.resolve(50.0), 100.0);
    assert_eq!(abs.resolve(-20.0), 100.0);

    let rel = Coordinate::Relative(10.0);
    assert_eq!(rel.resolve(50.0), 60.0);
    assert_eq!(rel.resolve(-20.0), -10.0);

    let rel_neg = Coordinate::Relative(-5.0);
    assert_eq!(rel_neg.resolve(50.0), 45.0);

    let local = Coordinate::Local(15.0);
    assert_eq!(local.resolve(30.0), 45.0);
}

#[test]
fn test_coordinates3_parsing_and_resolution() {
    // Absolute
    let c = Coordinates3::parse("10", "20", "30").unwrap();
    assert_eq!(c.resolve((0.0, 0.0, 0.0)), (10.0, 20.0, 30.0));
    assert_eq!(c.resolve((50.0, 60.0, 70.0)), (10.0, 20.0, 30.0));

    // Relative
    let c_rel = Coordinates3::parse("~5", "~-2", "~").unwrap();
    assert_eq!(c_rel.resolve((100.0, 64.0, 200.0)), (105.0, 62.0, 200.0));

    // Local
    let c_loc = Coordinates3::parse("^1", "^2", "^3").unwrap();
    assert_eq!(c_loc.resolve((10.0, 20.0, 30.0)), (11.0, 22.0, 33.0));

    // Mixed relative and absolute
    let c_mixed = Coordinates3::parse("~5", "64", "~-5").unwrap();
    assert_eq!(c_mixed.resolve((10.0, 20.0, 30.0)), (15.0, 64.0, 25.0));

    // FromStr
    let from_str: Coordinates3 = "~1.5 ~2.5 ~3.5".parse().unwrap();
    assert_eq!(from_str.resolve((0.0, 0.0, 0.0)), (1.5, 2.5, 3.5));

    // Reject mixing local and world coordinates
    assert!(Coordinates3::parse("^1", "~2", "3").is_err());
    assert!(Coordinates3::parse("^1", "64", "^3").is_err());
    assert!(Coordinates3::parse("~1", "^2", "~3").is_err());
    assert!("^1 ~2 3".parse::<Coordinates3>().is_err());
    assert!("1 2".parse::<Coordinates3>().is_err());
    assert!("1 2 3 4".parse::<Coordinates3>().is_err());
}

#[test]
fn test_target_selector_parsing() {
    assert_eq!(
        TargetSelector::parse("@a").unwrap(),
        TargetSelector::AllPlayers
    );
    assert_eq!(
        TargetSelector::parse("@p").unwrap(),
        TargetSelector::NearestPlayer
    );
    assert_eq!(TargetSelector::parse("@s").unwrap(), TargetSelector::Self_);
    assert_eq!(
        TargetSelector::parse("@r").unwrap(),
        TargetSelector::RandomPlayer
    );
    assert_eq!(
        TargetSelector::parse("Steve").unwrap(),
        TargetSelector::Named("Steve".to_string())
    );
    assert_eq!(
        TargetSelector::parse("Alex_99").unwrap(),
        TargetSelector::Named("Alex_99".to_string())
    );

    // Invalid selectors
    assert!(TargetSelector::parse("@e").is_err());
    assert!(TargetSelector::parse("@all").is_err());
    assert!(TargetSelector::parse("").is_err());
    assert!(TargetSelector::parse("   ").is_err());
    // Name too long (> 16 chars)
    assert!(TargetSelector::parse("PlayerNameTooLongForMinecraft").is_err());
    // Invalid characters
    assert!(TargetSelector::parse("Bad Name").is_err());
    assert!(TargetSelector::parse("Player!").is_err());
}

#[test]
fn test_gamemode_parsing() {
    assert_eq!(GameMode::parse("survival").unwrap(), GameMode::Survival);
    assert_eq!(GameMode::parse("s").unwrap(), GameMode::Survival);
    assert_eq!(GameMode::parse("0").unwrap(), GameMode::Survival);

    assert_eq!(GameMode::parse("creative").unwrap(), GameMode::Creative);
    assert_eq!(GameMode::parse("c").unwrap(), GameMode::Creative);
    assert_eq!(GameMode::parse("1").unwrap(), GameMode::Creative);

    assert_eq!(GameMode::parse("adventure").unwrap(), GameMode::Adventure);
    assert_eq!(GameMode::parse("a").unwrap(), GameMode::Adventure);
    assert_eq!(GameMode::parse("2").unwrap(), GameMode::Adventure);

    assert_eq!(GameMode::parse("spectator").unwrap(), GameMode::Spectator);
    assert_eq!(GameMode::parse("sp").unwrap(), GameMode::Spectator);
    assert_eq!(GameMode::parse("3").unwrap(), GameMode::Spectator);

    // Case insensitivity
    assert_eq!(GameMode::parse("CREATIVE").unwrap(), GameMode::Creative);
    assert_eq!(GameMode::parse("SuRvIvAl").unwrap(), GameMode::Survival);

    // Invalid
    assert!(GameMode::parse("invalid").is_err());
    assert!(GameMode::parse("4").is_err());
    assert!(GameMode::parse("").is_err());
}

#[test]
fn test_tokenizer_preserves_empty_quoted_arguments() {
    assert_eq!(
        tokenize_command("tp \"\" Bob").unwrap(),
        vec!["tp".to_string(), String::new(), "Bob".to_string()]
    );
    assert_eq!(
        tokenize_command("gamemode creative ''").unwrap(),
        vec![
            "gamemode".to_string(),
            "creative".to_string(),
            String::new()
        ]
    );
    assert_eq!(
        tokenize_command("say  a   b ").unwrap(),
        vec!["say".to_string(), "a".to_string(), "b".to_string()]
    );
}
