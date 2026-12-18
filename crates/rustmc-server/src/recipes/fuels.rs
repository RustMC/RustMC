//! What burns in furnaces, smokers and blast furnaces, for how long, and how
//! fast they cook, all from the official data.
//!
//! Why: every fuel names its burn time and cooking speed in its item report
//! (`minecraft:cooking_fuel`), as small formulas in the data
//! (`context_int_provider`, `context_float_provider`), which depend on the
//! block through a predicate (`predicate/block/fast_cooking`). Reading them
//! keeps RustMC right for every fuel without a list of its own.
//! Done: numbers, references to other providers, `minecraft:div` and
//! `minecraft:conditional`, and `minecraft:match_block` predicates; the times
//! and speeds of every fuel item for all three blocks.
//! Not done: other provider and predicate types, which no fuel of 26.3 uses
//! and which are refused when the data is loaded.
//!
//! Sources: the official 26.3 data generator's item reports and
//! `data/minecraft/{context_int_provider,context_float_provider,predicate}`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::FurnaceKind;
use crate::server::items::ItemTable;

/// Nesting allowed for providers that refer to other providers.
const MAX_DEPTH: usize = 16;
/// Where whole-number and decimal providers are kept.
const INT_PROVIDERS: &str = "context_int_provider";
const FLOAT_PROVIDERS: &str = "context_float_provider";

/// Why the fuel data could not be read.
#[derive(Debug)]
pub enum FuelError {
    Io(PathBuf, std::io::Error),
    Invalid(String),
}

impl std::fmt::Display for FuelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Invalid(what) => write!(f, "fuel data: {what}"),
        }
    }
}

impl std::error::Error for FuelError {}

/// What a fuel does in one kind of furnace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Burn {
    pub ticks: u16,
    pub speed: f32,
}

/// Every fuel, by item name, for each kind of furnace in [`FurnaceKind::ALL`].
#[derive(Debug, Default, Clone)]
pub struct FuelTable {
    burns: HashMap<String, [Burn; FurnaceKind::ALL.len()]>,
    speeds: [f32; FurnaceKind::ALL.len()],
}

/// Reads providers and predicates below a data root.
struct Formulas<'a> {
    data: &'a Path,
    files: HashMap<PathBuf, Value>,
}

impl Formulas<'_> {
    fn file(&mut self, folder: &str, id: &str) -> Result<Value, FuelError> {
        let path = id.strip_prefix("minecraft:").unwrap_or(id);
        let file = self
            .data
            .join("minecraft")
            .join(folder)
            .join(format!("{path}.json"));
        if let Some(value) = self.files.get(&file) {
            return Ok(value.clone());
        }
        let text =
            std::fs::read_to_string(&file).map_err(|error| FuelError::Io(file.clone(), error))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| FuelError::Invalid(format!("{}: {error}", file.display())))?;
        self.files.insert(file, value.clone());
        Ok(value)
    }

    /// Whether the predicate `id` holds for `block`.
    fn holds(&mut self, id: &str, block: &str) -> Result<bool, FuelError> {
        let predicate = self.file("predicate", id)?;
        match predicate.get("type").and_then(Value::as_str) {
            Some("minecraft:match_block") => Ok(predicate
                .get("blocks")
                .and_then(Value::as_array)
                .is_some_and(|blocks| blocks.iter().any(|entry| entry.as_str() == Some(block)))),
            other => Err(FuelError::Invalid(format!(
                "predicate {id} of type {other:?}"
            ))),
        }
    }

    /// The value of the provider in field `name` of `value`.
    fn part(
        &mut self,
        folder: &str,
        value: &Value,
        name: &str,
        block: &str,
        depth: usize,
    ) -> Result<f64, FuelError> {
        let inner = value
            .get(name)
            .ok_or_else(|| FuelError::Invalid(format!("provider without {name}")))?
            .clone();
        self.number(folder, &inner, block, depth + 1)
    }

    /// The value of a provider in `folder` for `block`.
    fn number(
        &mut self,
        folder: &str,
        value: &Value,
        block: &str,
        depth: usize,
    ) -> Result<f64, FuelError> {
        if depth > MAX_DEPTH {
            return Err(FuelError::Invalid("providers nest too deeply".to_owned()));
        }
        if let Some(number) = value.as_f64() {
            return Ok(number);
        }
        if let Some(id) = value.as_str() {
            let referred = self.file(folder, id)?;
            return self.number(folder, &referred, block, depth + 1);
        }
        match value.get("type").and_then(Value::as_str) {
            Some("minecraft:div") => {
                let left = self.part(folder, value, "left", block, depth)?;
                let right = self.part(folder, value, "right", block, depth)?;
                if right == 0.0 {
                    return Err(FuelError::Invalid("division by zero".to_owned()));
                }
                // Whole numbers divide as whole numbers.
                Ok(if folder == INT_PROVIDERS {
                    (left / right).trunc()
                } else {
                    left / right
                })
            }
            Some("minecraft:conditional") => {
                let condition =
                    value
                        .get("condition")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            FuelError::Invalid("conditional without condition".to_owned())
                        })?;
                let branch = if self.holds(condition, block)? {
                    "on_true"
                } else {
                    "on_false"
                };
                self.part(folder, value, branch, block, depth)
            }
            other => Err(FuelError::Invalid(format!("provider of type {other:?}"))),
        }
    }
}

impl FuelTable {
    /// Works out every fuel of `items` with the formulas below `data`, the
    /// data root that holds `minecraft/`.
    pub fn load(data: &Path, items: &ItemTable) -> Result<Self, FuelError> {
        let mut formulas = Formulas {
            data,
            files: HashMap::new(),
        };
        let mut table = Self::default();
        let mut speeds: [Option<f32>; FurnaceKind::ALL.len()] = [None; FurnaceKind::ALL.len()];
        for (item, (time, speed)) in items.cooking_fuels() {
            let mut burns = [Burn {
                ticks: 0,
                speed: 0.0,
            }; FurnaceKind::ALL.len()];
            for (index, kind) in FurnaceKind::ALL.iter().enumerate() {
                let block = kind.block_id();
                let ticks = formulas.number(INT_PROVIDERS, &Value::from(time), block, 0)?;
                let speed = formulas.number(FLOAT_PROVIDERS, &Value::from(speed), block, 0)? as f32;
                burns[index] = Burn {
                    ticks: u16::try_from(ticks as i64)
                        .map_err(|_| FuelError::Invalid(format!("{item} burns {ticks} ticks")))?,
                    speed,
                };
                if *speeds[index].get_or_insert(speed) != speed {
                    return Err(FuelError::Invalid(format!(
                        "{item} cooks at another speed in {block}"
                    )));
                }
            }
            table.burns.insert(item.to_owned(), burns);
        }
        for (index, speed) in speeds.into_iter().enumerate() {
            table.speeds[index] = speed.unwrap_or(1.0);
        }
        Ok(table)
    }

    /// What `item` does in `kind`, if it burns there.
    #[must_use]
    pub fn burn(&self, kind: FurnaceKind, item: &str) -> Option<Burn> {
        self.burns
            .get(item)
            .map(|burns| burns[kind.index()])
            .filter(|burn| burn.ticks > 0)
    }

    /// How many ticks `item` burns in `kind`, or `0` if it does not.
    #[must_use]
    pub fn ticks_for(&self, kind: FurnaceKind, item: &str) -> u16 {
        self.burn(kind, item).map_or(0, |burn| burn.ticks)
    }

    /// Whether `item` burns in `kind`.
    #[must_use]
    pub fn is_fuel(&self, kind: FurnaceKind, item: &str) -> bool {
        self.burn(kind, item).is_some()
    }

    /// How fast `kind` cooks, the same for all its fuels.
    #[must_use]
    pub fn speed(&self, kind: FurnaceKind) -> f32 {
        self.speeds
            .get(kind.index())
            .copied()
            .filter(|speed| *speed > 0.0)
            .unwrap_or(1.0)
    }

    /// A table with the given fuels, for tests: `(item, furnace ticks)`,
    /// halved and doubled in speed for smokers and blast furnaces.
    #[cfg(test)]
    pub fn for_tests(fuels: &[(&str, u16)]) -> Self {
        let burns = fuels
            .iter()
            .map(|(item, ticks)| {
                let burns = FurnaceKind::ALL.map(|kind| {
                    let fast = kind != FurnaceKind::Furnace;
                    Burn {
                        ticks: if fast { ticks / 2 } else { *ticks },
                        speed: if fast { 2.0 } else { 1.0 },
                    }
                });
                ((*item).to_owned(), burns)
            })
            .collect();
        let speeds = FurnaceKind::ALL.map(|kind| {
            if kind == FurnaceKind::Furnace {
                1.0
            } else {
                2.0
            }
        });
        Self { burns, speeds }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formulas of 26.3 for coal, written into a data folder.
    fn data_folder() -> PathBuf {
        // Tests run at the same time, so each gets a folder of its own.
        static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("rustmc-fuel-data-{}-{call}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let write = |path: &str, text: &str| {
            let file = dir.join("minecraft").join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
            std::fs::write(file, text).expect("write");
        };
        write(
            "context_int_provider/cooking/time_coal.json",
            r#"{"type":"minecraft:div","left":1600,"right":{"type":"minecraft:conditional","condition":"minecraft:block/fast_cooking","on_false":"minecraft:cooking/normal","on_true":"minecraft:cooking/fast"}}"#,
        );
        write("context_int_provider/cooking/normal.json", "1");
        write("context_int_provider/cooking/fast.json", "2");
        write(
            "context_float_provider/cooking/speed_default.json",
            r#"{"type":"minecraft:conditional","condition":"minecraft:block/fast_cooking","on_false":1.0,"on_true":2.0}"#,
        );
        write(
            "predicate/block/fast_cooking.json",
            r#"{"type":"minecraft:match_block","blocks":["minecraft:smoker","minecraft:blast_furnace"]}"#,
        );
        dir
    }

    #[test]
    fn the_formulas_of_a_fuel_give_its_times_and_speeds() {
        let dir = data_folder();
        let items = ItemTable::with_cooking_fuel(
            "minecraft:coal",
            "minecraft:cooking/time_coal",
            "minecraft:cooking/speed_default",
        );
        let table = FuelTable::load(&dir, &items).expect("load");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            table.ticks_for(FurnaceKind::Furnace, "minecraft:coal"),
            1_600
        );
        assert_eq!(table.ticks_for(FurnaceKind::Smoking, "minecraft:coal"), 800);
        assert_eq!(
            table.ticks_for(FurnaceKind::Blasting, "minecraft:coal"),
            800
        );
        assert_eq!(table.speed(FurnaceKind::Furnace), 1.0);
        assert_eq!(table.speed(FurnaceKind::Blasting), 2.0);
        assert!(!table.is_fuel(FurnaceKind::Furnace, "minecraft:stone"));
    }

    #[test]
    fn unknown_formulas_are_refused() {
        let dir = data_folder();
        std::fs::write(
            dir.join("minecraft/context_int_provider/cooking/normal.json"),
            r#"{"type":"minecraft:random"}"#,
        )
        .expect("write");
        let items = ItemTable::with_cooking_fuel(
            "minecraft:coal",
            "minecraft:cooking/time_coal",
            "minecraft:cooking/speed_default",
        );
        let result = FuelTable::load(&dir, &items);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(result.is_err());
    }
}
