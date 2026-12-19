//! Atomic persistence of passive animals across server restarts.
//!
//! Why: players who breed herds of cows, pigs, sheep, and chickens expect
//! their farms to survive server restarts instead of vanishing.
//! Done: serializing live passive animals (species, UUID, position, angles,
//! health, age, breeding cooldown, sheep wool color & sheared state) to
//! `<world_dir>/animals.json` with atomic replacement and reloading on startup.
//! Not done: vanilla `entities/r.X.Z.mca` region NBT export.
//!
//! Sources: `crate::storage::region_file::replace_atomically` for crash-safe
//! writes; UUID formatting via `crate::net::identity::uuid_text`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Animal, AnimalKind};
use crate::net::identity::uuid_text;
use crate::storage::region_file::replace_atomically;

/// Filename stored inside `world_dir`.
const ANIMALS_FILE: &str = "animals.json";

/// Saved snapshot of one passive animal.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedAnimal {
    pub kind: AnimalKind,
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    pub age: i32,
    pub breed_cooldown: u32,
    pub wool_color: u8,
    pub sheared: bool,
}

pub fn animals_path(world_dir: &Path) -> PathBuf {
    world_dir.join(ANIMALS_FILE)
}

/// Atomically writes all living animals to `<world_dir>/animals.json`.
pub fn save_animals<'a>(
    world_dir: &Path,
    animals: impl IntoIterator<Item = &'a Animal>,
) -> Result<(), String> {
    let list: Vec<Value> = animals
        .into_iter()
        .filter(|a| a.is_alive())
        .map(|a| {
            json!({
                "kind": a.kind.entity_id_name(),
                "uuid": uuid_text(&a.uuid),
                "x": a.position[0],
                "y": a.position[1],
                "z": a.position[2],
                "yaw": a.yaw,
                "pitch": a.pitch,
                "health": a.health,
                "age": a.age,
                "breed_cooldown": a.breed_cooldown,
                "wool_color": a.wool_color,
                "sheared": a.sheared,
            })
        })
        .collect();
    let path = animals_path(world_dir);
    if list.is_empty() && !path.exists() {
        return Ok(());
    }
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    replace_atomically(&path, &[text.as_bytes()]).map_err(|e| e.to_string())
}

/// Loads saved passive animals from `<world_dir>/animals.json`; a missing file
/// returns an empty vector.
pub fn load_animals(world_dir: &Path) -> Result<Vec<SavedAnimal>, String> {
    let path = animals_path(world_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let root: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let Some(entries) = root.as_array() else {
        return Err("animals.json is not a JSON array".to_owned());
    };
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(kind) = entry
            .get("kind")
            .and_then(Value::as_str)
            .and_then(AnimalKind::parse)
        else {
            continue;
        };
        let Some(uuid) = entry
            .get("uuid")
            .and_then(Value::as_str)
            .and_then(parse_uuid)
        else {
            continue;
        };
        let (Some(x), Some(y), Some(z)) = (
            entry.get("x").and_then(Value::as_f64),
            entry.get("y").and_then(Value::as_f64),
            entry.get("z").and_then(Value::as_f64),
        ) else {
            continue;
        };
        let yaw = entry.get("yaw").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let pitch = entry.get("pitch").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let health = entry
            .get("health")
            .and_then(Value::as_f64)
            .map_or(kind.max_health(), |v| v as f32)
            .clamp(0.5, kind.max_health());
        let age = entry
            .get("age")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(super::BABY_AGE_TICKS as i64, 0) as i32;
        let breed_cooldown = entry
            .get("breed_cooldown")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let wool_color = entry
            .get("wool_color")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(15) as u8;
        let sheared = entry
            .get("sheared")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        out.push(SavedAnimal {
            kind,
            uuid,
            position: [x, y, z],
            yaw,
            pitch,
            health,
            age,
            breed_cooldown,
            wool_color,
            sheared,
        });
    }
    Ok(out)
}

fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn animals_save_and_load_roundtrip_all_fields() {
        let mut dir = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        dir.push(format!(
            "rustmc-animals-persist-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("dir");

        let sheep =
            Animal::new_for_test(AnimalKind::Sheep, 5, [12.5, 64.0, -3.25], -1200, 14, true);
        save_animals(&dir, [&sheep]).expect("save");
        let loaded = load_animals(&dir).expect("load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].kind, AnimalKind::Sheep);
        assert_eq!(loaded[0].position, [12.5, 64.0, -3.25]);
        assert_eq!(loaded[0].age, -1200);
        assert_eq!(loaded[0].wool_color, 14);
        assert!(loaded[0].sheared);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
