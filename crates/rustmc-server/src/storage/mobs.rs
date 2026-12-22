//! Animals and monsters as they stand in entity files.
//!
//! Why: a herd has to be there after a restart, also after the world was open
//! on the official server.
//! Done: what every mob has: place, speed, look, health and identity; all its
//! other tags are kept and written back unchanged.
//! TODO: mobs that ride or carry others, monsters that are young and mobs
//! without a will of their own (`NoAI`) are not read, and stay in their files.
//!
//! Sources: the files the official 26.3 server wrote for eight kinds of mobs
//! (docs/provenance/saved-files.md).

use std::collections::BTreeMap;

use super::entities::{Placed, entity_id};
use super::nbt::Tag;

/// Tags of a new mob as the official server writes them, where a missing one
/// would not mean the same.
fn new_mob_tags() -> BTreeMap<String, Tag> {
    let tags = [
        ("Air", Tag::Short(300)),
        ("Fire", Tag::Short(0)),
        ("fall_distance", Tag::Double(0.0)),
        ("Invulnerable", Tag::Byte(0)),
        ("PortalCooldown", Tag::Int(0)),
        ("PersistenceRequired", Tag::Byte(0)),
        ("CanPickUpLoot", Tag::Byte(0)),
        ("LeftHanded", Tag::Byte(0)),
        ("AbsorptionAmount", Tag::Float(0.0)),
        ("HurtTime", Tag::Short(0)),
        ("DeathTime", Tag::Short(0)),
    ];
    tags.map(|(name, tag)| (name.to_owned(), tag)).into()
}

/// One animal or monster.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedMob {
    /// The name of its kind, such as `minecraft:cow`.
    pub id: String,
    pub placed: Placed,
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    /// Its other tags, those of its kind among them.
    pub other: BTreeMap<String, Tag>,
}

impl SavedMob {
    /// A mob that appears now.
    pub fn new(id: &str, uuid: [u8; 16], position: [f64; 3], yaw: f32, health: f32) -> Self {
        Self {
            id: id.to_owned(),
            placed: Placed {
                uuid,
                position,
                velocity: [0.0; 3],
                on_ground: false,
            },
            yaw,
            pitch: 0.0,
            health,
            other: new_mob_tags(),
        }
    }

    /// The entity as it stands in a file.
    pub fn tag(&self) -> Tag {
        let mut tags = self.other.clone();
        self.placed.write(&mut tags);
        tags.extend(
            [
                ("id", Tag::String(self.id.clone())),
                (
                    "Rotation",
                    Tag::List([self.yaw, self.pitch].map(Tag::Float).to_vec()),
                ),
                ("Health", Tag::Float(self.health)),
            ]
            .map(|(name, tag)| (name.to_owned(), tag)),
        );
        Tag::Compound(tags)
    }

    /// Reads a living mob in `chunk` that RustMC can move and show.
    pub fn read(tag: &Tag, chunk: (i32, i32)) -> Option<Self> {
        let Tag::Compound(tags) = tag else {
            return None;
        };
        let is_set = |name| {
            tag.get(name)
                .and_then(Tag::as_i32)
                .is_some_and(|set| set != 0)
        };
        if is_set("NoAI") || is_set("IsBaby") || tags.contains_key("Passengers") {
            return None;
        }
        let health = match tag.get("Health")? {
            Tag::Float(health) if health.is_finite() && *health > 0.0 => *health,
            _ => return None,
        };
        let turned = match tag.get("Rotation")?.as_list()? {
            [Tag::Float(yaw), Tag::Float(pitch)] => [*yaw, *pitch],
            _ => return None,
        };
        let [yaw, pitch] = turned.map(|angle| if angle.is_finite() { angle } else { 0.0 });
        Some(Self {
            id: entity_id(tag)?.to_owned(),
            placed: Placed::read(tag, chunk)?,
            yaw,
            pitch,
            health,
            other: tags.clone(),
        })
    }
}

#[cfg(test)]
mod tests;
