//! Animals between the world and its files.
//!
//! Why: players who breed herds of cows, pigs, sheep, and chickens expect
//! their farms to survive server restarts instead of vanishing.
//! Done: what each kind adds to the tags all mobs have; animals of the
//! `animals.json` of earlier versions move into the entity files once.
//! TODO: the look of cows, pigs and chickens from warm and cold places is kept
//! but not shown.
//!
//! Sources: the files the official 26.3 server wrote (docs/provenance/saved-files.md).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::{Animal, AnimalKind, BABY_AGE_TICKS};
use crate::server::game::Game;
use crate::server::game::entity_files::{ChunkPos, Kept};
use crate::server::log;
use crate::server::world::view::chunk_of;
use crate::storage::mobs::SavedMob;
use crate::storage::nbt::Tag;

/// Where earlier versions kept animals, in the world's folder.
const OLD_FILE: &str = "animals.json";
/// The name it gets when its animals are in the entity files.
const OLD_FILE_DONE: &str = "animals.json.old";

/// Young if negative, and else how long until it can breed again.
const AGE: &str = "Age";
const IN_LOVE: &str = "InLove";
const COLOR: &str = "Color";
const SHEARED: &str = "Sheared";
const EGG_TIME: &str = "EggLayTime";

/// Wool colors there are.
const COLORS: i32 = 16;

impl Kept for Animal {
    fn uuid(&self) -> [u8; 16] {
        self.uuid
    }

    fn position(&self) -> [f64; 3] {
        self.position
    }

    fn saved_in(&mut self) -> &mut Option<ChunkPos> {
        &mut self.saved_in
    }

    fn tag(&self) -> Option<Tag> {
        if !self.is_alive() {
            return None;
        }
        let ticks = |ticks: u32| i32::try_from(ticks).unwrap_or(i32::MAX);
        let mut mob = SavedMob::new(
            self.kind.entity_id_name(),
            self.uuid,
            self.position,
            self.yaw,
            self.health,
        );
        mob.placed.velocity = self.velocity;
        mob.placed.on_ground = self.on_ground;
        mob.pitch = self.pitch;
        mob.other.extend(self.other.clone());
        self.exposure.write(&mut mob.other, self.position[1]);
        let mut set = |name: &str, tag| mob.other.insert(name.to_owned(), tag);
        let age = if self.is_baby() {
            self.age
        } else {
            ticks(self.breed_cooldown)
        };
        set(AGE, Tag::Int(age));
        set(IN_LOVE, Tag::Int(ticks(self.in_love_ticks)));
        match self.kind {
            AnimalKind::Sheep => {
                set(COLOR, Tag::Byte(self.wool_color as i8));
                set(SHEARED, Tag::Byte(i8::from(self.sheared)));
            }
            AnimalKind::Chicken => {
                set(EGG_TIME, Tag::Int(ticks(self.egg_ticks)));
            }
            AnimalKind::Cow | AnimalKind::Pig => {}
        }
        Some(mob.tag())
    }
}

impl Animal {
    /// Takes over what the tags of its kind say.
    pub(super) fn read_tags(&mut self, tags: BTreeMap<String, Tag>) {
        let number = |name| tags.get(name).and_then(Tag::as_i32);
        let ticks = |name| number(name).and_then(|ticks| u32::try_from(ticks).ok());
        self.age = number(AGE).unwrap_or(0).clamp(BABY_AGE_TICKS, 0);
        self.breed_cooldown = ticks(AGE).unwrap_or(0);
        self.in_love_ticks = ticks(IN_LOVE).unwrap_or(0);
        self.wool_color = number(COLOR)
            .filter(|color| (0..COLORS).contains(color))
            .unwrap_or(0) as u8;
        self.sheared = number(SHEARED) == Some(1);
        if let Some(ticks) = ticks(EGG_TIME) {
            self.egg_ticks = ticks;
        }
        self.other = tags;
    }
}

impl Game {
    /// Moves the animals of an earlier version into the entity files. If that
    /// fails they stay where they are for the next start.
    pub(in crate::server::game) fn adopt_old_animals(&mut self) {
        let path = self.source.files.folder().join(OLD_FILE);
        let moved = read_old_animals(&path).and_then(|animals| {
            let Some(animals) = animals else {
                return Ok(0);
            };
            let count = animals.len();
            let mut chunks: BTreeMap<ChunkPos, Vec<Tag>> = BTreeMap::new();
            for animal in &animals {
                let [x, _, z] = animal.placed.position;
                chunks.entry(chunk_of(x, z)).or_default().push(animal.tag());
            }
            // A start that was cut short may have written them already.
            let is_written = |tag: &Tag, chunk| {
                SavedMob::read(tag, chunk).is_some_and(|saved| {
                    let uuid = saved.placed.uuid;
                    animals.iter().any(|animal| animal.placed.uuid == uuid)
                })
            };
            let files = &self.source.files;
            files
                .save_entities(chunks, is_written, 0)
                .map_err(|error| error.to_string())?;
            std::fs::rename(&path, path.with_file_name(OLD_FILE_DONE))
                .map_err(|error| error.to_string())?;
            Ok(count)
        });
        match moved {
            Ok(0) => {}
            Ok(count) => log::event("old_animals_moved", &[("count", &count)]),
            Err(error) => log::event("old_animals_failed", &[("error", &error)]),
        }
    }
}

/// The animals of an earlier version; none if there is no such file.
fn read_old_animals(path: &Path) -> Result<Option<Vec<SavedMob>>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let entries: Vec<Value> = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(Some(entries.iter().filter_map(read_old_animal).collect()))
}

fn read_old_animal(entry: &Value) -> Option<SavedMob> {
    let number = |name| entry.get(name).and_then(Value::as_f64);
    let whole = |name| entry.get(name).and_then(Value::as_i64).unwrap_or(0) as i32;
    let kind = AnimalKind::parse(entry.get("kind")?.as_str()?)?;
    let uuid = parse_uuid(entry.get("uuid")?.as_str()?)?;
    let position = [number("x")?, number("y")?, number("z")?];
    let yaw = number("yaw").unwrap_or(0.0) as f32;
    let health = number("health").map_or(kind.max_health(), |health| health as f32);
    let mut animal = SavedMob::new(kind.entity_id_name(), uuid, position, yaw, health);
    let mut set = |name: &str, tag| animal.other.insert(name.to_owned(), tag);
    let age = whole("age");
    let cooldown = whole("breed_cooldown");
    set(AGE, Tag::Int(if age < 0 { age } else { cooldown }));
    if kind == AnimalKind::Sheep {
        let sheared = entry.get("sheared").and_then(Value::as_bool);
        set(COLOR, Tag::Byte(whole("wool_color") as i8));
        set(SHEARED, Tag::Byte(i8::from(sheared == Some(true))));
    }
    Some(animal)
}

fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let hex = text.replace('-', "");
    let number = u128::from_str_radix(&hex, 16).ok()?;
    (hex.len() == 32).then_some(number.to_be_bytes())
}

#[cfg(test)]
mod tests;
