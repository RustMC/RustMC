//! Carrying out parsed commands against the world and the players.
//!
//! Why: every command's effect goes through the same game-loop paths as
//! play (teleports, inventory, the clock), so clients stay in step.
//! Done: the commands listed in `commands`, with replies modelled on
//! vanilla's wording; selectors `@a`, `@s`, `@p`, `@r` and player names.
//! TODO: drop items on the ground when `give` finds no room.
//!
//! Sources: minecraft.wiki `Commands/<name>` for each command;
//! `Java Edition protocol/Packets` (Game Event 3 "Change game mode",
//! Set Container Slot, Synchronize Player Position, Set Time).

use super::Game;
use super::chat::Sender;
use super::commands::{
    BanKind, COMMANDS, Command, Destination, TimeAction, TimeQuery, WhitelistAction, required_level,
};
use super::movement::in_world;
use crate::commands::TargetSelector;
use crate::item::ItemStack;
use crate::java_packets::play::clientbound;
use crate::net::crypto::random_bytes;
use crate::net::framing::Packet;
use crate::net::identity::offline_uuid;
use crate::server::access::ip_bans::{ip_text, parse_ip};
use crate::server::access::{DEFAULT_BAN_REASON, Terms};
use crate::server::connection::{ConnectionId, Outgoing};
use crate::server::join::{GameMode, abilities, ability, set_time, teleport};
use crate::server::launch::properties;
use crate::server::log;
use crate::server::world::view::chunk_of;

/// Game Event 3: the player's game mode changed.
pub const GAME_EVENT_CHANGE_GAME_MODE: u8 = 3;
/// Reason given to a kicked player when the operator names none (vanilla's
/// default).
pub const DEFAULT_KICK_REASON: &str = "Kicked by an operator";
/// Vanilla's `argument.player.unknown`.
pub(super) const UNKNOWN_PLAYER: &str = "That player does not exist";
/// Ticks in a Minecraft day.
const TICKS_PER_DAY: u64 = crate::commands::TICKS_PER_DAY;

type Outcome = Result<String, String>;

#[cfg(test)]
mod tests;

impl Game {
    /// Runs one parsed command; the text is the reply either way.
    pub(super) fn execute(&mut self, sender: Sender, command: Command) -> Outcome {
        match command {
            Command::Help => Ok(self.help(sender)),
            Command::Version => {
                self.show_version(sender);
                Ok(String::new())
            }
            Command::List => Ok(self.list()),
            Command::Say(text) => {
                let line = format!("[{}] {text}", self.name_of(sender));
                if let Some(packet) = super::chat::system_message(&line) {
                    self.broadcast(packet);
                }
                Ok(String::new())
            }
            Command::GameMode { mode, target } => {
                let targets = match target {
                    Some(selector) => self.resolve_targets(sender, &selector)?,
                    None => vec![self.sender_player(sender)?],
                };
                let mut names = Vec::new();
                for id in targets {
                    self.set_game_mode(id, mode);
                    names.push(self.name_of(Sender::Player(id)));
                }
                Ok(format!(
                    "Set game mode to {} for {}",
                    mode_name(mode),
                    names.join(", ")
                ))
            }
            Command::Teleport {
                targets,
                destination,
            } => self.teleport_command(sender, targets, &destination),
            Command::Give {
                targets,
                item,
                count,
            } => self.give(sender, &targets, &item, count),
            Command::Time(action) => Ok(self.time(action)),
            Command::Difficulty(None) => {
                Ok(format!("The difficulty is {}", self.difficulty.title()))
            }
            Command::Difficulty(Some(difficulty)) => {
                self.set_difficulty(difficulty);
                Ok(format!(
                    "The difficulty has been set to {}",
                    difficulty.title()
                ))
            }
            Command::Summon { entity, position } => self.summon(sender, &entity, position.as_ref()),
            Command::Kick { target, reason } => {
                let targets = self.resolve_targets(sender, &target)?;
                let reason = reason.unwrap_or_else(|| DEFAULT_KICK_REASON.to_owned());
                let mut names = Vec::new();
                for id in targets {
                    names.push(self.name_of(Sender::Player(id)));
                    self.remove_player(id, &reason);
                }
                Ok(format!("Kicked {}: {reason}", names.join(", ")))
            }
            Command::Ban { player, reason } => self.ban(sender, &player, reason),
            Command::Pardon(player) => self.pardon(&player),
            Command::BanIp { target, reason } => self.ban_ip(sender, &target, reason),
            Command::PardonIp(address) => self.pardon_ip(&address),
            Command::BanList(kind) => Ok(self.banlist(kind)),
            Command::Whitelist(action) => self.whitelist(action),
            Command::Op(name) => self.op(&name, true),
            Command::Deop(name) => self.op(&name, false),
            Command::Stop => {
                self.stop_requested = true;
                Ok("Stopping the server".to_owned())
            }
        }
    }

    fn help(&self, sender: Sender) -> String {
        let level = self.level_of(sender);
        COMMANDS
            .iter()
            .filter(|(name, _, _)| required_level(name).is_some_and(|need| level >= need))
            .map(|(_, _, usage)| *usage)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn list(&self) -> String {
        let mut names: Vec<&str> = self
            .players
            .values()
            .map(|player| player.profile.name.as_str())
            .collect();
        names.sort_unstable();
        format!(
            "There are {} of a max of {} players online: {}",
            names.len(),
            self.config.max_players,
            names.join(", ")
        )
    }

    /// The sender as a player, for commands without an explicit target.
    fn sender_player(&self, sender: Sender) -> Result<ConnectionId, String> {
        match sender {
            Sender::Player(id) if self.players.contains_key(&id) => Ok(id),
            _ => Err("A player is required to run this command here".to_owned()),
        }
    }

    /// The online player called `name`. Offline mode allows names that differ
    /// only in case, so the exact spelling wins and a guess is refused.
    fn named(&self, name: &str) -> Result<Option<ConnectionId>, String> {
        let mut similar = Vec::new();
        for (id, player) in &self.players {
            if player.profile.name == name {
                return Ok(Some(*id));
            }
            if player.profile.name.eq_ignore_ascii_case(name) {
                similar.push(*id);
            }
        }
        match similar.as_slice() {
            [] => Ok(None),
            [only] => Ok(Some(*only)),
            _ => Err(format!(
                "Several players are called {name}; use the exact spelling"
            )),
        }
    }

    /// The players a selector names.
    fn resolve_targets(
        &self,
        sender: Sender,
        selector: &TargetSelector,
    ) -> Result<Vec<ConnectionId>, String> {
        let mut by_name: Vec<(&str, ConnectionId)> = self
            .players
            .iter()
            .map(|(id, player)| (player.profile.name.as_str(), *id))
            .collect();
        by_name.sort_unstable();
        let found = match selector {
            TargetSelector::AllPlayers => by_name.iter().map(|(_, id)| *id).collect(),
            TargetSelector::Self_ => vec![self.sender_player(sender)?],
            TargetSelector::Named(name) => self.named(name)?.into_iter().collect(),
            TargetSelector::NearestPlayer => {
                let origin = self
                    .players
                    .get(&self.sender_player(sender)?)
                    .map(|p| p.position);
                let nearest = origin.and_then(|origin| {
                    self.players
                        .iter()
                        .map(|(id, player)| (distance_sq(origin, player.position), *id))
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, id)| id)
                });
                nearest.into_iter().collect()
            }
            TargetSelector::RandomPlayer => {
                let mut bytes = [0u8; 8];
                random_bytes(&mut bytes).map_err(|_| "No random source".to_owned())?;
                let index = (u64::from_be_bytes(bytes) % by_name.len().max(1) as u64) as usize;
                by_name.get(index).map(|(_, id)| *id).into_iter().collect()
            }
        };
        if found.is_empty() {
            Err("No player was found".to_owned())
        } else {
            Ok(found)
        }
    }

    fn set_game_mode(&mut self, id: ConnectionId, mode: GameMode) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.game_mode = mode;
        let allowed = mode.ability_flags() & ability::ALLOW_FLYING != 0;
        player.flying = mode == GameMode::Spectator || (allowed && player.flying);
        let mut event = vec![GAME_EVENT_CHANGE_GAME_MODE];
        event.extend(f32::from(mode as u8).to_be_bytes());
        player.handle.send(Outgoing::Packet(Packet {
            id: clientbound::GAME_EVENT,
            body: event,
        }));
        player
            .handle
            .send(Outgoing::Packet(abilities(mode, player.flying)));
        self.announce_game_mode(id);
    }

    fn teleport_command(
        &mut self,
        sender: Sender,
        targets: Option<TargetSelector>,
        destination: &Destination,
    ) -> Outcome {
        let targets = match &targets {
            Some(selector) => self.resolve_targets(sender, selector)?,
            None => vec![self.sender_player(sender)?],
        };
        let mut rotation = None;
        let position = match destination {
            Destination::Player(selector) => {
                let to = self.resolve_targets(sender, selector)?;
                let [only] = to.as_slice() else {
                    return Err(
                        "Only one player is allowed, but the selector allows more".to_owned()
                    );
                };
                let to = self.players.get(only).ok_or("No player was found")?;
                rotation = Some((to.yaw, to.pitch));
                to.position
            }
            Destination::Position(coordinates) => {
                let origin = match sender {
                    Sender::Player(id) => self.players.get(&id).map(|p| p.position),
                    Sender::Console => None,
                };
                if !coordinates.is_absolute() && origin.is_none() {
                    return Err("The console can only use absolute coordinates".to_owned());
                }
                let [x, y, z] = origin.unwrap_or_default();
                let (x, y, z) = coordinates.resolve((x, y, z));
                [x, y, z]
            }
        };
        if !in_world(position) {
            return Err("Cannot teleport outside the world".to_owned());
        }
        let mut names = Vec::new();
        for id in targets {
            // Going to a player also means looking the way they do.
            if let Some((yaw, pitch)) = rotation
                && let Some(player) = self.players.get_mut(&id)
            {
                (player.yaw, player.pitch) = (yaw, pitch);
            }
            self.teleport_player(id, position);
            names.push(self.name_of(Sender::Player(id)));
        }
        Ok(format!(
            "Teleported {} to {:.2}, {:.2}, {:.2}",
            names.join(", "),
            position[0],
            position[1],
            position[2]
        ))
    }

    /// Moves a player and makes their client follow.
    pub(super) fn teleport_player(&mut self, id: ConnectionId, position: [f64; 3]) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.next_teleport_id = player.next_teleport_id.wrapping_add(1);
        let teleport_id = player.next_teleport_id;
        player.awaiting_teleport = Some(teleport_id);
        player.position = position;
        player.moved = true;
        player.health.reset_fall();
        player.handle.send(Outgoing::Packet(teleport(
            teleport_id,
            position,
            player.yaw,
            player.pitch,
        )));
        for out in player.view.recenter(chunk_of(position[0], position[2])) {
            player.handle.send(out);
        }
    }

    fn give(
        &mut self,
        sender: Sender,
        targets: &TargetSelector,
        item: &str,
        count: u32,
    ) -> Outcome {
        let max_stack = self
            .items
            .max_stack(item)
            .ok_or_else(|| format!("Unknown item '{item}'"))?;
        let targets = self.resolve_targets(sender, targets)?;
        let mut lines = Vec::new();
        for id in targets {
            let Some(player) = self.players.get_mut(&id) else {
                continue;
            };
            let before = player.slots();
            let mut remaining = count;
            while remaining > 0 {
                let size = remaining.min(u32::from(max_stack)) as u16;
                let Ok(stack) = ItemStack::try_new(item, size, max_stack) else {
                    break;
                };
                match player.inventory.grant_item(stack) {
                    Ok(left) => {
                        remaining -= u32::from(size - left);
                        if left > 0 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let given = count - remaining;
            player.sync_changed_slots(&before, &self.ids, &self.dynamic_ids);
            let name = player.profile.name.clone();
            lines.push(if remaining == 0 {
                format!("Gave {given} [{item}] to {name}")
            } else {
                format!("Gave {given} [{item}] to {name}; {remaining} did not fit")
            });
        }
        Ok(lines.join("\n"))
    }

    fn time(&mut self, action: TimeAction) -> String {
        let reply = match action {
            TimeAction::Set(value) => {
                self.day_time = value;
                format!("Set the time to {value}")
            }
            TimeAction::Add(value) => {
                self.day_time = self.day_time.saturating_add(value);
                format!("Set the time to {}", self.day_time % TICKS_PER_DAY)
            }
            TimeAction::Query(TimeQuery::DayTime) => {
                return format!("The time is {}", self.day_time % TICKS_PER_DAY);
            }
            TimeAction::Query(TimeQuery::GameTime) => return format!("The time is {}", self.tick),
            TimeAction::Query(TimeQuery::Day) => {
                return format!("The time is {}", self.day_time / TICKS_PER_DAY);
            }
        };
        if let Ok(packet) = set_time(self.tick, self.day_time, &self.manifest) {
            self.broadcast(packet);
        }
        reply
    }

    fn summon(
        &mut self,
        sender: Sender,
        entity: &str,
        coords: Option<&crate::commands::Coordinates3>,
    ) -> Outcome {
        let origin = match sender {
            Sender::Player(id) => self.players.get(&id).map(|p| p.position),
            Sender::Console => None,
        };
        let pos = match coords {
            Some(c) => {
                if !c.is_absolute() && origin.is_none() {
                    return Err("The console can only use absolute coordinates".to_owned());
                }
                let [x, y, z] = origin.unwrap_or(self.spawn);
                let (rx, ry, rz) = c.resolve((x, y, z));
                [rx, ry, rz]
            }
            None => origin.unwrap_or(self.spawn),
        };
        if !in_world(pos) {
            return Err("Cannot summon outside the world".to_owned());
        }
        if let Some(kind) = super::animals::AnimalKind::parse(entity) {
            self.spawn_animal(kind, pos, false, None)
                .ok_or_else(|| format!("{} entity type is not registered", kind.display_name()))?;
            return Ok(format!("Summoned new {}", kind.display_name()));
        }
        if let Some(kind) = super::monsters::MonsterKind::parse(entity) {
            if self.difficulty == super::combat::Difficulty::Peaceful {
                return Err("Cannot summon hostile mobs in Peaceful difficulty".to_owned());
            }
            self.spawn_monster(kind, pos)
                .ok_or_else(|| format!("{} entity type is not registered", kind.display_name()))?;
            return Ok(format!("Summoned new {}", kind.display_name()));
        }
        Err(format!("Unsupported entity type '{entity}'"))
    }

    fn op(&mut self, name: &str, grant: bool) -> Outcome {
        let stored = (!grant).then(|| self.ops.uuid_of(name)).flatten();
        let (id, uuid, name) = self.resolve_profile(name, stored)?;
        let changed = if grant {
            self.ops.grant(uuid, &name)
        } else {
            self.ops.revoke(&uuid)
        }
        .map_err(|error| format!("Could not save the operator list: {error}"))?;
        if changed {
            self.access.write(|access| access.sync_op(uuid, grant));
        }
        if let Some(id) = id {
            self.send_permission_level(id);
        }
        Ok(match (changed, grant) {
            (true, true) => format!("Made {name} a server operator"),
            (true, false) => format!("Made {name} no longer a server operator"),
            (false, true) => "Nothing changed. The player already is an operator".to_owned(),
            (false, false) => "Nothing changed. The player is not an operator".to_owned(),
        })
    }

    /// The UUID already stored for the player a command takes off a list.
    /// It finds players by the name the list knows, also after a rename.
    fn stored_uuid(&self, command: &Command) -> Option<[u8; 16]> {
        match command {
            Command::Pardon(name) => self.access.read(|access| access.banned_uuid(name)),
            Command::Whitelist(WhitelistAction::Remove(name)) => {
                self.access.read(|access| access.whitelisted_uuid(name))
            }
            Command::Deop(name) => self.ops.uuid_of(name),
            _ => None,
        }
    }

    /// The player name in `command` that has to be looked up at Mojang before
    /// it can run. In offline mode the name alone gives the UUID.
    pub(super) fn profile_to_look_up(&self, command: &Command) -> Option<String> {
        let name = match command {
            Command::Ban { player: name, .. }
            | Command::Pardon(name)
            | Command::Whitelist(WhitelistAction::Add(name) | WhitelistAction::Remove(name))
            | Command::Op(name)
            | Command::Deop(name) => name,
            _ => return None,
        };
        let known = !self.config.online_mode
            || !matches!(self.named(name), Ok(None))
            || self.stored_uuid(command).is_some()
            || self.profiles.get(name).is_some();
        (!known).then(|| name.clone())
    }

    /// The player `name` refers to: someone online, the `stored` UUID of the
    /// list being changed, in offline mode the offline UUID of the name, or an
    /// account seen or looked up before.
    fn resolve_profile(
        &self,
        name: &str,
        stored: Option<[u8; 16]>,
    ) -> Result<(Option<ConnectionId>, [u8; 16], String), String> {
        let online = self
            .named(name)?
            .and_then(|id| Some((id, self.players.get(&id)?)));
        if let Some((id, player)) = online {
            return Ok((Some(id), player.profile.uuid, player.profile.name.clone()));
        }
        if let Some(uuid) = stored {
            return Ok((None, uuid, name.to_owned()));
        }
        if !self.config.online_mode {
            return Ok((None, offline_uuid(name), name.to_owned()));
        }
        self.profiles
            .get(name)
            .map(|account| (None, account.uuid, account.name.clone()))
            .ok_or_else(|| UNKNOWN_PLAYER.to_owned())
    }

    fn ban(&mut self, sender: Sender, name: &str, reason: Option<String>) -> Outcome {
        let (online_id, uuid, resolved_name) = self.resolve_profile(name, None)?;
        let source = self.name_of(sender);
        let display_reason = reason
            .as_deref()
            .filter(|r| !r.is_empty())
            .unwrap_or(DEFAULT_BAN_REASON)
            .to_owned();
        let added = self
            .access
            .ban_add(uuid, &resolved_name, &source, reason)
            .map_err(|error| format!("Could not save the ban list: {error}"))?;
        if !added {
            return Err("Nothing changed. The player is already banned".to_owned());
        }
        if let Some(id) = online_id {
            // Vanilla kicks with this key only; the reason shows at the next login.
            self.remove_player_translated(id, "multiplayer.disconnect.banned");
        }
        Ok(format!("Banned {resolved_name}: {display_reason}"))
    }

    fn pardon(&mut self, name: &str) -> Outcome {
        let stored = self.access.read(|access| access.banned_uuid(name));
        let (_, uuid, _) = self.resolve_profile(name, stored)?;
        let removed = self
            .access
            .ban_remove(uuid)
            .map_err(|error| format!("Could not save the ban list: {error}"))?;
        match removed {
            Some(stored_name) => Ok(format!("Unbanned {stored_name}")),
            None => Err("Nothing changed. The player isn't banned".to_owned()),
        }
    }

    /// Bans an address, or that of a player who is on, and disconnects
    /// everybody who plays from it.
    fn ban_ip(&mut self, sender: Sender, target: &str, reason: Option<String>) -> Outcome {
        let ip = match parse_ip(target) {
            Some(ip) => ip,
            None => self
                .named(target)?
                .and_then(|id| self.players.get(&id))
                .map(|player| player.handle.peer.ip().to_canonical())
                .ok_or("Invalid IP address or unknown player")?,
        };
        let source = self.name_of(sender);
        let shown = reason.as_deref().unwrap_or(DEFAULT_BAN_REASON).to_owned();
        let added = self
            .access
            .ban_ip(ip, &source, reason)
            .map_err(|error| format!("Could not save the ban list: {error}"))?;
        if !added {
            return Err("Nothing changed. That IP is already banned".to_owned());
        }
        let affected: Vec<(ConnectionId, String)> = self
            .players
            .iter()
            .filter(|(_, player)| player.handle.peer.ip().to_canonical() == ip)
            .map(|(id, player)| (*id, player.profile.name.clone()))
            .collect();
        let mut reply = format!("Banned IP {}: {shown}", ip_text(ip));
        if !affected.is_empty() {
            let names: Vec<&str> = affected.iter().map(|(_, name)| name.as_str()).collect();
            let count = affected.len();
            reply += &format!("\nThis ban affects {count} player(s): {}", names.join(", "));
        }
        // Whoever bans their own address reads the reply before they go.
        let own = match sender {
            Sender::Player(id) if affected.iter().any(|(gone, _)| *gone == id) => {
                self.players.get(&id)
            }
            _ => None,
        };
        let told = own.is_some();
        if let Some(player) = own {
            for packet in reply.lines().filter_map(super::chat::system_message) {
                player.handle.send(Outgoing::Packet(packet));
            }
        }
        for (id, _) in affected {
            self.remove_player_translated(id, "multiplayer.disconnect.ip_banned");
        }
        Ok(if told { String::new() } else { reply })
    }

    fn pardon_ip(&mut self, address: &str) -> Outcome {
        let ip = parse_ip(address).ok_or("Invalid IP address")?;
        let lifted = self
            .access
            .pardon_ip(ip)
            .map_err(|error| format!("Could not save the ban list: {error}"))?;
        if lifted {
            Ok(format!("Unbanned IP {}", ip_text(ip)))
        } else {
            Err("Nothing changed. That IP isn't banned".to_owned())
        }
    }

    fn banlist(&self, kind: BanKind) -> String {
        let (players, addresses) = self
            .access
            .read(|access| (access.active_bans(), access.active_ip_bans()));
        let players = players.into_iter().map(|ban| (ban.name, ban.terms));
        let addresses = addresses
            .into_iter()
            .map(|ban| (ip_text(ban.ip), ban.terms));
        let bans: Vec<(String, Terms)> = match kind {
            BanKind::All => players.chain(addresses).collect(),
            BanKind::Players => players.collect(),
            BanKind::Addresses => addresses.collect(),
        };
        if bans.is_empty() {
            return "There are no bans".to_owned();
        }
        let mut lines = vec![format!("There are {} ban(s):", bans.len())];
        lines.extend(bans.iter().map(|(who, terms)| {
            let reason = terms.display_reason();
            format!("{who} was banned by {}: {reason}", terms.source)
        }));
        lines.join("\n")
    }

    /// Turns the whitelist on or off and writes `white-list` to
    /// `server.properties`, as the official server does. `None` if it already
    /// was that way; else what to add to the reply, which is a line of its own
    /// when the change will not outlast a restart.
    fn set_whitelist(&mut self, enabled: bool) -> Option<String> {
        if !self
            .access
            .write(|access| access.set_whitelist_enabled(enabled))
        {
            return None;
        }
        let Some(path) = &self.config.properties_file else {
            log::event("whitelist_setting_not_saved", &[("whitelist", &enabled)]);
            return Some(format!(
                "\nThis lasts until the server stops. Set `whitelist = {enabled}` in its configuration file to keep it"
            ));
        };
        match properties::set_value(path, "white-list", &enabled.to_string()) {
            Ok(()) => Some(String::new()),
            Err(error) => {
                log::event("properties_save_failed", &[("error", &error)]);
                Some(
                    "\nThis lasts until the server stops: server.properties could not be saved"
                        .to_owned(),
                )
            }
        }
    }

    fn whitelist(&mut self, action: WhitelistAction) -> Outcome {
        match action {
            WhitelistAction::On => {
                let Some(warning) = self.set_whitelist(true) else {
                    return Err("Whitelist is already turned on".to_owned());
                };
                self.kick_unlisted_if_enforced();
                Ok(format!("Whitelist is now turned on{warning}"))
            }
            WhitelistAction::Off => {
                let Some(warning) = self.set_whitelist(false) else {
                    return Err("Whitelist is already turned off".to_owned());
                };
                Ok(format!("Whitelist is now turned off{warning}"))
            }
            WhitelistAction::List => {
                let names = self.access.read(|access| access.whitelist_names());
                if names.is_empty() {
                    Ok("There are no whitelisted players".to_owned())
                } else {
                    Ok(format!(
                        "There are {} whitelisted player(s): {}",
                        names.len(),
                        names.join(", ")
                    ))
                }
            }
            WhitelistAction::Reload => {
                self.access.whitelist_reload();
                self.kick_unlisted_if_enforced();
                Ok("Reloaded the whitelist".to_owned())
            }
            WhitelistAction::Add(name) => {
                let (_, uuid, resolved_name) = self.resolve_profile(&name, None)?;
                let added = self
                    .access
                    .whitelist_add(uuid, &resolved_name)
                    .map_err(|error| format!("Could not save the whitelist: {error}"))?;
                if added {
                    Ok(format!("Added {resolved_name} to the whitelist"))
                } else {
                    Err("Player is already whitelisted".to_owned())
                }
            }
            WhitelistAction::Remove(name) => {
                let stored = self.access.read(|access| access.whitelisted_uuid(&name));
                let (_, uuid, _) = self.resolve_profile(&name, stored)?;
                let removed = self
                    .access
                    .whitelist_remove(uuid)
                    .map_err(|error| format!("Could not save the whitelist: {error}"))?;
                match removed {
                    Some(stored_name) => {
                        self.kick_unlisted_if_enforced();
                        Ok(format!("Removed {stored_name} from the whitelist"))
                    }
                    None => Err("Player is not whitelisted".to_owned()),
                }
            }
        }
    }

    fn kick_unlisted_if_enforced(&mut self) {
        let should_kick = self
            .access
            .read(|access| access.whitelist_enabled() && access.enforce_whitelist());
        if !should_kick {
            return;
        }
        let to_kick: Vec<ConnectionId> = self
            .players
            .iter()
            .filter(|(_, p)| {
                !self
                    .access
                    .read(|a| a.is_whitelisted_or_op(&p.profile.uuid))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in to_kick {
            self.remove_player_translated(id, "multiplayer.disconnect.not_whitelisted");
        }
    }
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

fn mode_name(mode: GameMode) -> &'static str {
    match mode {
        GameMode::Survival => "Survival Mode",
        GameMode::Creative => "Creative Mode",
        GameMode::Adventure => "Adventure Mode",
        GameMode::Spectator => "Spectator Mode",
    }
}
