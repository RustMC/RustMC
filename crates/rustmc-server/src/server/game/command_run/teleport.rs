//! `/tp`: moving players and turning them.
//!
//! Why: a teleport must move the player on the server and in their own game at
//! the same moment, and must not turn somebody who should keep their view.
//! Done: to a place, a player, and to a place with a rotation, facing a place or
//! facing a player.
//! TODO: teleporting mobs, facing them, and coordinates with `^`.
//!
//! Sources: packets and angles of 33 commands on the official Java 26.3 server
//! (docs/provenance/commands.md).

use super::*;
use crate::commands::{Coordinate, Coordinates3};
use crate::java_wire::put_varint;
use crate::protocol::movement::normalize_yaw;
use crate::server::game::commands::Look;
use crate::server::game::reach::eye_position;
use crate::server::join::{Turn, teleport_turning};

/// Leaves the view of the player as it is.
const KEEP_VIEW: [Turn; 2] = [Turn::By(0.0); 2];
/// Furthest up or down a player can look, in degrees.
const STEEPEST: f32 = 90.0;

/// What `facing` points at once the player has arrived.
enum Target {
    Place([f64; 3]),
    Player { id: ConnectionId, eyes: bool },
}

/// Yaw and pitch of the look from `from` to `to`.
fn angles(from: [f64; 3], to: [f64; 3]) -> (f32, f32) {
    let [x, y, z] = [0, 1, 2].map(|axis| to[axis] - from[axis]);
    let yaw = z.atan2(x).to_degrees() - 90.0;
    let pitch = -y.atan2(x.hypot(z)).to_degrees();
    (normalize_yaw(yaw as f32), pitch as f32)
}

/// How a player who looks along `now` turns to `angle`, which counts from
/// `origin` if it is relative.
fn turn(angle: Coordinate, origin: f32, now: f32) -> Turn {
    let degrees = angle.resolve(f64::from(origin)) as f32;
    if angle.is_absolute() {
        Turn::To(degrees)
    } else {
        Turn::By(degrees - now)
    }
}

/// Player Look At: the client turns from its feet to a place, or to an entity
/// and there to its eyes or feet.
fn look_at(place: [f64; 3], entity: Option<(i32, bool)>) -> Packet {
    const FROM_FEET: u32 = 0;
    let mut body = Vec::new();
    put_varint(FROM_FEET, &mut body);
    for value in place {
        body.extend(value.to_be_bytes());
    }
    body.push(u8::from(entity.is_some()));
    if let Some((entity, eyes)) = entity {
        put_varint(entity as u32, &mut body);
        put_varint(u32::from(eyes), &mut body);
    }
    Packet {
        id: clientbound::PLAYER_LOOK_AT,
        body,
    }
}

impl Game {
    pub(super) fn teleport_command(
        &mut self,
        sender: Sender,
        targets: Option<TargetSelector>,
        destination: &Destination,
    ) -> Outcome {
        let targets = match &targets {
            Some(selector) => self.resolve_targets(sender, selector)?,
            None => vec![self.sender_player(sender)?],
        };
        let (position, look) = match destination {
            Destination::Player(selector) => {
                let to = self.one_player(sender, selector)?;
                let to = self.players.get(&to).ok_or("No player was found")?;
                // Going to a player also means looking the way they do.
                let look = Look::Rotation(
                    Coordinate::Absolute(f64::from(to.yaw)),
                    Coordinate::Absolute(f64::from(to.pitch)),
                );
                (to.position, Some(look))
            }
            Destination::Position(at) => (self.place(sender, at)?, None),
            Destination::Facing(at, look) => (self.place(sender, at)?, Some(look.clone())),
        };
        if !in_world(position) {
            return Err("Cannot teleport outside the world".to_owned());
        }
        let facing = match &look {
            Some(Look::At(at)) => Some(Target::Place(self.place(sender, at)?)),
            Some(Look::Player { target, eyes }) => Some(Target::Player {
                id: self.one_player(sender, target)?,
                eyes: *eyes,
            }),
            Some(Look::Rotation(..)) | None => None,
        };
        let origin = match sender {
            Sender::Player(id) => self.players.get(&id).map(|p| (p.yaw, p.pitch)),
            Sender::Console => None,
        }
        .unwrap_or_default();
        let mut names = Vec::new();
        for id in targets {
            let turns = match (&look, self.players.get(&id)) {
                (Some(Look::Rotation(yaw, pitch)), Some(player)) => [
                    turn(*yaw, origin.0, player.yaw),
                    turn(*pitch, origin.1, player.pitch),
                ],
                _ => KEEP_VIEW,
            };
            self.teleport_player(id, position, turns);
            if let Some(target) = &facing {
                self.face(id, target);
            }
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

    fn one_player(
        &self,
        sender: Sender,
        selector: &TargetSelector,
    ) -> Result<ConnectionId, String> {
        match self.resolve_targets(sender, selector)?.as_slice() {
            [only] => Ok(*only),
            _ => Err("Only one player is allowed, but the selector allows more".to_owned()),
        }
    }

    /// The place `coordinates` mean for `sender`.
    fn place(&self, sender: Sender, coordinates: &Coordinates3) -> Result<[f64; 3], String> {
        let origin = match sender {
            Sender::Player(id) => self.players.get(&id).map(|p| p.position),
            Sender::Console => None,
        };
        if !coordinates.is_absolute() && origin.is_none() {
            return Err("The console can only use absolute coordinates".to_owned());
        }
        let [x, y, z] = origin.unwrap_or_default();
        let (x, y, z) = coordinates.resolve((x, y, z));
        Ok([x, y, z])
    }

    /// Moves and turns a player and makes their client follow.
    fn teleport_player(&mut self, id: ConnectionId, position: [f64; 3], turns: [Turn; 2]) {
        let Some(player) = self.players.get_mut(&id) else {
            return;
        };
        player.next_teleport_id = player.next_teleport_id.wrapping_add(1);
        let teleport_id = player.next_teleport_id;
        player.awaiting_teleport = Some(teleport_id);
        player.position = position;
        let [yaw, pitch] = turns;
        let yaw = yaw.wrapped();
        player.yaw = normalize_yaw(yaw.apply(player.yaw));
        player.pitch = pitch.apply(player.pitch).clamp(-STEEPEST, STEEPEST);
        player.moved = true;
        player.health.exposure.reset_fall();
        player.handle.send(Outgoing::Packet(teleport_turning(
            teleport_id,
            position,
            [yaw, pitch],
        )));
        for out in player.view.recenter(chunk_of(position[0], position[2])) {
            player.handle.send(out);
        }
    }

    /// Turns a player who just arrived to `target`.
    fn face(&mut self, id: ConnectionId, target: &Target) {
        let (place, entity) = match *target {
            Target::Place(place) => (place, None),
            Target::Player { id, eyes } => {
                let Some(seen) = self.players.get(&id) else {
                    return;
                };
                let place = if eyes {
                    eye_position(seen.position, seen.sneaking)
                } else {
                    seen.position
                };
                (place, Some((seen.entity_id, eyes)))
            }
        };
        if let Some(player) = self.players.get_mut(&id) {
            (player.yaw, player.pitch) = angles(player.position, place);
            player.handle.send(Outgoing::Packet(look_at(place, entity)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_point_along_the_axes_and_up_and_down() {
        let from = [10.5, -50.0, 10.5];
        for (to, expected) in [
            ([10.5, -50.0, 15.5], (0.0, 0.0)),     // south
            ([5.5, -50.0, 10.5], (90.0, 0.0)),     // west
            ([14.5, -50.0, 10.5], (-90.0, 0.0)),   // east
            ([15.5, -45.0, 10.5], (-90.0, -45.0)), // up
            ([10.5, 60.0, 10.5], (-90.0, -90.0)),
        ] {
            let (yaw, pitch) = angles(from, to);
            assert!((yaw - expected.0).abs() < 1e-4, "{to:?}: yaw {yaw}");
            assert!((pitch - expected.1).abs() < 1e-4, "{to:?}: pitch {pitch}");
        }
        let (north, _) = angles(from, [10.5, -50.0, 0.5]);
        assert!((north.abs() - 180.0).abs() < 1e-4);
    }

    #[test]
    fn a_relative_angle_counts_from_the_sender_and_turns_from_the_view_of_the_player() {
        assert_eq!(turn(Coordinate::Absolute(30.0), 5.0, 7.0), Turn::To(30.0));
        assert_eq!(turn(Coordinate::Relative(0.0), 5.0, 5.0), Turn::By(0.0));
        assert_eq!(turn(Coordinate::Relative(10.0), 5.0, 7.0), Turn::By(8.0));
        assert_eq!(Turn::By(200.0).wrapped(), Turn::By(-160.0));
        assert_eq!(Turn::To(-181.0).wrapped(), Turn::To(179.0));
    }

    #[test]
    fn look_at_is_laid_out_as_by_the_official_server() {
        let hex = |packet: Packet| -> String {
            packet
                .body
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        };
        assert_eq!(
            hex(look_at([0.5, -50.0, 0.5], None)),
            "003fe0000000000000c0490000000000003fe000000000000000"
        );
        assert_eq!(
            hex(look_at([14.5, -50.0, 10.5], Some((0x41, false)))),
            "00402d000000000000c0490000000000004025000000000000014100"
        );
        assert!(hex(look_at([0.0; 3], Some((1, true)))).ends_with("010101"));
    }
}
