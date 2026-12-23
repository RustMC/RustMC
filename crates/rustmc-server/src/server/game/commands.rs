//! Parsing typed commands into the actions the game loop carries out.
//!
//! Why: parsing is pure and testable on its own; running a command needs
//! the world and players, which only the game loop owns.
//! Done: the commands in [`COMMANDS`], each with vanilla's permission level;
//! `version` is RustMC's own, as other server software has one.
//! TODO: selector arguments such as `@a[distance=..5]`, the other vanilla
//! commands, several players at once for `ban`, `op` and the whitelist.
//!
//! Sources: minecraft.wiki `Commands` and the page of each command (syntax
//! and required permission level), `Permission level`.

use super::hunger::Difficulty;
use crate::commands::{
    Coordinate, Coordinates3, GameMode as ModeName, MAX_GIVE_COUNT, TICKS_PER_DAY, TIME_DAY,
    TIME_MIDNIGHT, TIME_NIGHT, TIME_NOON, TargetSelector, tokenize_command,
};
use crate::server::join::GameMode;

/// Where a teleport goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    Position(Coordinates3),
    /// A place, and where to look from there.
    Facing(Coordinates3, Look),
    Player(TargetSelector),
}

/// Where a teleported player looks.
#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    /// Yaw and pitch in degrees; `~` counts from those of the sender.
    Rotation(Coordinate, Coordinate),
    At(Coordinates3),
    Player {
        target: TargetSelector,
        /// At the eyes instead of the feet.
        eyes: bool,
    },
}

/// What `/time query` reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeQuery {
    DayTime,
    GameTime,
    Day,
}

/// A change to the day clock or a question about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeAction {
    Set(u64),
    Add(u64),
    Query(TimeQuery),
}

/// A subcommand of `/whitelist`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhitelistAction {
    On,
    Off,
    List,
    Reload,
    Add(String),
    Remove(String),
}

/// A parsed command.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Help,
    Version,
    List,
    Say(String),
    GameMode {
        mode: GameMode,
        target: Option<TargetSelector>,
    },
    Teleport {
        targets: Option<TargetSelector>,
        destination: Destination,
    },
    Give {
        targets: TargetSelector,
        item: String,
        count: u32,
    },
    Time(TimeAction),
    Difficulty(Option<Difficulty>),
    Summon {
        entity: String,
        position: Option<Coordinates3>,
    },
    Kick {
        target: TargetSelector,
        reason: Option<String>,
    },
    Ban {
        player: String,
        reason: Option<String>,
    },
    Pardon(String),
    /// An address, or a player who is on.
    BanIp {
        target: String,
        reason: Option<String>,
    },
    PardonIp(String),
    BanList(BanKind),
    Whitelist(WhitelistAction),
    Op(String),
    Deop(String),
    Stop,
}

/// Which bans `banlist` shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BanKind {
    All,
    Players,
    Addresses,
}

impl Command {
    /// The command's name in [`COMMANDS`], which decides who may run it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Version => "version",
            Self::List => "list",
            Self::Say(_) => "say",
            Self::GameMode { .. } => "gamemode",
            Self::Teleport { .. } => "tp",
            Self::Give { .. } => "give",
            Self::Time(_) => "time",
            Self::Difficulty(_) => "difficulty",
            Self::Summon { .. } => "summon",
            Self::Kick { .. } => "kick",
            Self::Ban { .. } => "ban",
            Self::Pardon(_) => "pardon",
            Self::BanIp { .. } => "ban-ip",
            Self::PardonIp(_) => "pardon-ip",
            Self::BanList(_) => "banlist",
            Self::Whitelist(_) => "whitelist",
            Self::Op(_) => "op",
            Self::Deop(_) => "deop",
            Self::Stop => "stop",
        }
    }
}

/// Every command name with its required permission level and usage, in the
/// order `help` lists them. Levels follow the vanilla command pages.
pub const COMMANDS: [(&str, u8, &str); 20] = [
    ("help", 0, "/help"),
    ("version", 0, "/version"),
    ("list", 0, "/list"),
    ("say", 2, "/say <message>"),
    ("gamemode", 2, "/gamemode <mode> [<target>]"),
    (
        "tp",
        2,
        "/tp [<targets>] <location>|<destination> | /tp <targets> <location> <rotation>|facing <location>|facing entity <player> [eyes|feet]",
    ),
    ("give", 2, "/give <targets> <item> [<count>]"),
    (
        "time",
        2,
        "/time set|add <time> | /time query daytime|gametime|day",
    ),
    ("difficulty", 2, "/difficulty [<peaceful|easy|normal|hard>]"),
    ("summon", 2, "/summon <entity> [<x> <y> <z>]"),
    ("kick", 3, "/kick <target> [<reason>]"),
    ("ban", 3, "/ban <player> [<reason>]"),
    ("pardon", 3, "/pardon <player>"),
    ("ban-ip", 3, "/ban-ip <address|player> [<reason>]"),
    ("pardon-ip", 3, "/pardon-ip <address>"),
    ("banlist", 3, "/banlist [ips|players]"),
    (
        "whitelist",
        3,
        "/whitelist on|off|list|reload | /whitelist add|remove <player>",
    ),
    ("op", 3, "/op <player>"),
    ("deop", 3, "/deop <player>"),
    ("stop", 4, "/stop"),
];

/// The listed name for a command's other names.
fn listed_name(name: &str) -> &str {
    match name {
        "teleport" => "tp",
        "ver" => "version",
        _ => name,
    }
}

/// The permission level `name` requires, after aliases.
pub fn required_level(name: &str) -> Option<u8> {
    let name = listed_name(name);
    COMMANDS
        .iter()
        .find(|(command, _, _)| *command == name)
        .map(|(_, level, _)| *level)
}

/// The argument of a command that clients sign, with its name in the command
/// tree and its text exactly as typed.
pub fn message_argument(line: &str) -> Option<(&'static str, &str)> {
    let (name, rest) = line.split_once(' ')?;
    match listed_name(name) {
        "say" => Some(("message", rest)),
        "kick" | "ban" | "ban-ip" => rest.split_once(' ').map(|(_, reason)| ("reason", reason)),
        _ => None,
    }
}

/// Parses a command line, with or without its leading `/`.
pub fn parse(input: &str) -> Result<Command, String> {
    let input = input.strip_prefix('/').unwrap_or(input).trim();
    let (name, rest) = input.split_once(' ').unwrap_or((input, ""));
    let rest = rest.trim();
    let args = tokenize_command(rest).map_err(|error| error.to_string())?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let usage = || {
        let name = listed_name(name);
        COMMANDS
            .iter()
            .find(|(command, _, _)| *command == name)
            .map_or_else(
                || format!("Unknown command: {name}"),
                |(_, _, usage)| format!("Usage: {usage}"),
            )
    };
    let selector = |text: &str| TargetSelector::parse(text).map_err(|error| error.to_string());
    Ok(match (name, args.as_slice()) {
        ("help", []) => Command::Help,
        ("version" | "ver", []) => Command::Version,
        ("list", []) => Command::List,
        ("stop", []) => Command::Stop,
        ("say", [_, ..]) => Command::Say(rest.to_owned()),
        ("gamemode", [mode, target @ ..]) if target.len() <= 1 => Command::GameMode {
            mode: game_mode(mode)?,
            target: target.first().map(|t| selector(t)).transpose()?,
        },
        ("tp" | "teleport", [destination]) => Command::Teleport {
            targets: None,
            destination: Destination::Player(selector(destination)?),
        },
        ("tp" | "teleport", [targets, destination]) => Command::Teleport {
            targets: Some(selector(targets)?),
            destination: Destination::Player(selector(destination)?),
        },
        ("tp" | "teleport", [x, y, z]) => Command::Teleport {
            targets: None,
            destination: Destination::Position(coordinates(x, y, z)?),
        },
        ("tp" | "teleport", [targets, x, y, z]) => Command::Teleport {
            targets: Some(selector(targets)?),
            destination: Destination::Position(coordinates(x, y, z)?),
        },
        ("tp" | "teleport", [targets, x, y, z, look @ ..]) => Command::Teleport {
            targets: Some(selector(targets)?),
            destination: Destination::Facing(
                coordinates(x, y, z)?,
                look_of(look)?.ok_or_else(usage)?,
            ),
        },
        ("give", [targets, item]) => give(selector(targets)?, item, None)?,
        ("give", [targets, item, count]) => give(selector(targets)?, item, Some(count))?,
        ("time", ["set", value]) => Command::Time(TimeAction::Set(time_value(value, true)?)),
        ("time", ["add", value]) => Command::Time(TimeAction::Add(time_value(value, false)?)),
        ("time", ["query", what]) => Command::Time(TimeAction::Query(match *what {
            "daytime" => TimeQuery::DayTime,
            "gametime" => TimeQuery::GameTime,
            "day" => TimeQuery::Day,
            _ => return Err(usage()),
        })),
        ("difficulty", []) => Command::Difficulty(None),
        ("difficulty", [value]) => {
            Command::Difficulty(Some(Difficulty::parse(value).ok_or_else(usage)?))
        }
        ("summon", [entity]) => Command::Summon {
            entity: normalize_id(entity),
            position: None,
        },
        ("summon", [entity, x, y, z]) => Command::Summon {
            entity: normalize_id(entity),
            position: Some(coordinates(x, y, z)?),
        },
        ("kick", [target, reason @ ..]) => Command::Kick {
            target: selector(target)?,
            reason: (!reason.is_empty()).then(|| reason.join(" ")),
        },
        ("ban", [player, reason @ ..]) => Command::Ban {
            player: player_name(player)?,
            reason: (!reason.is_empty()).then(|| reason.join(" ")),
        },
        ("pardon", [player]) => Command::Pardon(player_name(player)?),
        ("ban-ip", [target, reason @ ..]) => Command::BanIp {
            target: (*target).to_owned(),
            reason: (!reason.is_empty()).then(|| reason.join(" ")),
        },
        ("pardon-ip", [address]) => Command::PardonIp((*address).to_owned()),
        ("banlist", []) => Command::BanList(BanKind::All),
        ("banlist", ["players"]) => Command::BanList(BanKind::Players),
        ("banlist", ["ips"]) => Command::BanList(BanKind::Addresses),
        ("whitelist", ["on"]) => Command::Whitelist(WhitelistAction::On),
        ("whitelist", ["off"]) => Command::Whitelist(WhitelistAction::Off),
        ("whitelist", ["list"]) => Command::Whitelist(WhitelistAction::List),
        ("whitelist", ["reload"]) => Command::Whitelist(WhitelistAction::Reload),
        ("whitelist", ["add", player]) => {
            Command::Whitelist(WhitelistAction::Add(player_name(player)?))
        }
        ("whitelist", ["remove", player]) => {
            Command::Whitelist(WhitelistAction::Remove(player_name(player)?))
        }
        ("op", [player]) => Command::Op(player_name(player)?),
        ("deop", [player]) => Command::Deop(player_name(player)?),
        _ => return Err(usage()),
    })
}

fn game_mode(text: &str) -> Result<GameMode, String> {
    Ok(
        match ModeName::parse(text).map_err(|error| error.to_string())? {
            ModeName::Survival => GameMode::Survival,
            ModeName::Creative => GameMode::Creative,
            ModeName::Adventure => GameMode::Adventure,
            ModeName::Spectator => GameMode::Spectator,
        },
    )
}

fn coordinates(x: &str, y: &str, z: &str) -> Result<Coordinates3, String> {
    let coordinates = Coordinates3::parse(x, y, z).map_err(|error| error.to_string())?;
    if coordinates.is_local() {
        return Err("Local coordinates (^) are not supported yet".to_owned());
    }
    Ok(Coordinates3 {
        x: middle_of_block(x, coordinates.x),
        z: middle_of_block(z, coordinates.z),
        ..coordinates
    })
}

/// A whole number for x or z means the middle of that block.
fn middle_of_block(text: &str, coordinate: Coordinate) -> Coordinate {
    match coordinate {
        Coordinate::Absolute(at) if !text.contains('.') => Coordinate::Absolute(at + 0.5),
        other => other,
    }
}

/// What follows the place of a teleport: a rotation, or `facing` something.
/// `None` if the words do not have that form.
fn look_of(words: &[&str]) -> Result<Option<Look>, String> {
    let at_player = |name: &str, eyes| {
        TargetSelector::parse(name)
            .map(|target| Some(Look::Player { target, eyes }))
            .map_err(|error| error.to_string())
    };
    match words {
        ["facing", "entity", name] | ["facing", "entity", name, "feet"] => at_player(name, false),
        ["facing", "entity", name, "eyes"] => at_player(name, true),
        ["facing", x, y, z] => Ok(Some(Look::At(coordinates(x, y, z)?))),
        ["facing", _] => Ok(None),
        [yaw, pitch] => Ok(Some(Look::Rotation(angle(yaw)?, angle(pitch)?))),
        _ => Ok(None),
    }
}

/// One angle in degrees, or `~` and a difference.
fn angle(text: &str) -> Result<Coordinate, String> {
    let angle = Coordinate::parse(text).map_err(|error| error.to_string())?;
    let (Coordinate::Absolute(degrees) | Coordinate::Relative(degrees)) = angle else {
        return Err("A rotation cannot use ^".to_owned());
    };
    // Angles are sent with less precision, which has a smaller range.
    if (degrees as f32).is_finite() {
        Ok(angle)
    } else {
        Err(format!("Invalid rotation '{text}'"))
    }
}

fn normalize_id(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

fn give(targets: TargetSelector, item: &str, count: Option<&&str>) -> Result<Command, String> {
    let count = match count {
        Some(text) => text
            .parse::<u32>()
            .ok()
            .filter(|count| (1..=MAX_GIVE_COUNT).contains(count))
            .ok_or_else(|| format!("Count must be from 1 to {MAX_GIVE_COUNT}"))?,
        None => 1,
    };
    let item = if item.contains(':') {
        item.to_owned()
    } else {
        format!("minecraft:{item}")
    };
    Ok(Command::Give {
        targets,
        item,
        count,
    })
}

/// A `/time` value: ticks, optionally with a `d`, `s` or `t` unit, or for
/// `set` one of the named times.
fn time_value(text: &str, named: bool) -> Result<u64, String> {
    if named {
        match text {
            "day" => return Ok(TIME_DAY),
            "noon" => return Ok(TIME_NOON),
            "night" => return Ok(TIME_NIGHT),
            "midnight" => return Ok(TIME_MIDNIGHT),
            _ => {}
        }
    }
    const TICKS_PER_SECOND: u64 = 20;
    let (number, scale) = match text.as_bytes().last() {
        Some(b'd') => (&text[..text.len() - 1], TICKS_PER_DAY),
        Some(b's') => (&text[..text.len() - 1], TICKS_PER_SECOND),
        Some(b't') => (&text[..text.len() - 1], 1),
        _ => (text, 1),
    };
    number
        .parse::<u64>()
        .ok()
        .and_then(|value| value.checked_mul(scale))
        .ok_or_else(|| format!("Invalid time: {text}"))
}

fn player_name(text: &str) -> Result<String, String> {
    match TargetSelector::parse(text).map_err(|error| error.to_string())? {
        TargetSelector::Named(name) => Ok(name),
        _ => Err("A player name is required".to_owned()),
    }
}

#[cfg(test)]
mod tests;
