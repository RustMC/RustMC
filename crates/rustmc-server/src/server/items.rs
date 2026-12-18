//! The item facts the server needs from the official data reports: which
//! items exist and how many fit in one stack.
//!
//! Why: commands such as `give` must build stacks with vanilla's stack
//! sizes (1 for tools, 16 for ender pearls, 64 for most items); guessing them
//! would put wrong stacks into inventories.
//! Done: `max_stack_size` and, for wearable items, `equippable` from every
//! per-item component report.
//! Not done: the other default components (tools, food and fuel).
//!
//! Source: the official 26.3 data generator's
//! `reports/minecraft/components/item/<name>.json`, whose `components` object
//! carries `minecraft:max_stack_size` for every item (1,658 items: 1,342 of
//! 64, 248 of 1 and 68 of 16 in the 26.3 reports).

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::world::container::EquipmentSlot;

/// Why the item reports could not be loaded.
#[derive(Debug)]
pub enum ItemTableError {
    Io(PathBuf, std::io::Error),
    Malformed(PathBuf, &'static str),
    Empty(PathBuf),
}

impl fmt::Display for ItemTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Malformed(path, what) => write!(f, "{}: no valid {what}", path.display()),
            Self::Empty(path) => write!(f, "{}: no item reports", path.display()),
        }
    }
}

/// Where an item is worn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worn {
    pub slot: EquipmentSlot,
    /// Whether using the item in hand puts it on.
    pub by_use: bool,
}

/// What the server knows about one item.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    max_stack: u16,
    max_damage: Option<u32>,
    worn: Option<Worn>,
    /// The burn time and speed providers of `minecraft:cooking_fuel`.
    cooking_fuel: Option<(String, String)>,
}

/// Item facts by namespaced item name.
#[derive(Debug, Default)]
pub struct ItemTable {
    items: HashMap<String, Item>,
}

impl ItemTable {
    /// Loads every `<name>.json` in the component report directory.
    pub fn load(directory: &Path) -> Result<Self, ItemTableError> {
        let io = |error| ItemTableError::Io(directory.to_path_buf(), error);
        let mut items = HashMap::new();
        for entry in std::fs::read_dir(directory).map_err(io)? {
            let path = entry.map_err(io)?.path();
            let Some(name) = path
                .extension()
                .filter(|extension| *extension == "json")
                .and(path.file_stem())
                .and_then(|stem| stem.to_str())
            else {
                continue;
            };
            let text = std::fs::read_to_string(&path)
                .map_err(|error| ItemTableError::Io(path.clone(), error))?;
            let item = parse_item(&text)
                .ok_or_else(|| ItemTableError::Malformed(path.clone(), "max_stack_size"))?;
            items.insert(format!("minecraft:{name}"), item);
        }
        if items.is_empty() {
            return Err(ItemTableError::Empty(directory.to_path_buf()));
        }
        Ok(Self { items })
    }

    /// The stack size of `item`, accepting names with or without the
    /// `minecraft:` namespace; `None` for an unknown item.
    pub fn max_stack(&self, item: &str) -> Option<u16> {
        self.lookup(item).map(|item| item.max_stack)
    }

    /// The durability (`minecraft:max_damage`) of `item`, if it can take damage.
    pub fn max_damage(&self, item: &str) -> Option<u32> {
        self.lookup(item)?.max_damage
    }

    /// Where `item` is worn by players, if it is.
    pub fn worn(&self, item: &str) -> Option<Worn> {
        self.items.get(item)?.worn
    }

    /// Every item that burns, with its burn time and speed providers.
    pub fn cooking_fuels(&self) -> impl Iterator<Item = (&str, (&str, &str))> {
        self.items.iter().filter_map(|(name, item)| {
            let (time, speed) = item.cooking_fuel.as_ref()?;
            Some((name.as_str(), (time.as_str(), speed.as_str())))
        })
    }

    /// A table with one fuel item, for tests.
    #[cfg(test)]
    pub fn with_cooking_fuel(name: &str, time: &str, speed: &str) -> Self {
        let item = Item {
            max_stack: 64,
            max_damage: None,
            worn: None,
            cooking_fuel: Some((time.to_owned(), speed.to_owned())),
        };
        Self {
            items: HashMap::from([(name.to_owned(), item)]),
        }
    }

    fn lookup(&self, item: &str) -> Option<&Item> {
        match item.split_once(':') {
            Some(_) => self.items.get(item),
            None => self.items.get(&format!("minecraft:{item}")),
        }
    }

    /// Builds a table from `(name, size)` pairs, for tests.
    #[cfg(test)]
    pub fn from_pairs(pairs: &[(&str, u16)]) -> Self {
        Self {
            items: pairs
                .iter()
                .map(|(name, max_stack)| {
                    let item = Item {
                        max_stack: *max_stack,
                        max_damage: None,
                        worn: None,
                        cooking_fuel: None,
                    };
                    ((*name).to_owned(), item)
                })
                .collect(),
        }
    }

    /// Builds a table from `(name, max_stack, max_damage)` triples, for tests.
    #[cfg(test)]
    pub fn from_damage_triples(triples: &[(&str, u16, Option<u32>)]) -> Self {
        Self {
            items: triples
                .iter()
                .map(|(name, max_stack, max_damage)| {
                    let item = Item {
                        max_stack: *max_stack,
                        max_damage: *max_damage,
                        worn: None,
                        cooking_fuel: None,
                    };
                    ((*name).to_owned(), item)
                })
                .collect(),
        }
    }
}

fn parse_item(text: &str) -> Option<Item> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let components = value.get("components")?;
    let size = components.get("minecraft:max_stack_size")?.as_u64()?;
    let max_damage = components
        .get("minecraft:max_damage")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v > 0);
    let worn = components.get("minecraft:equippable").and_then(|worn| {
        Some(Worn {
            slot: EquipmentSlot::from_name(worn.get("slot")?.as_str()?)?,
            by_use: worn.get("swappable").and_then(serde_json::Value::as_bool) != Some(false),
        })
    });
    let cooking_fuel = components.get("minecraft:cooking_fuel").and_then(|fuel| {
        let provider = |key| fuel.get(key)?.as_str().map(str::to_owned);
        Some((provider("burn_time")?, provider("speed_multiplier")?))
    });
    Some(Item {
        max_stack: u16::try_from(size).ok().filter(|size| *size > 0)?,
        max_damage,
        worn,
        cooking_fuel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_stack_size_component_and_rejects_reports_without_it() {
        let size = |text| parse_item(text).map(|item| item.max_stack);
        assert_eq!(
            size(r#"{"components":{"minecraft:max_stack_size":16}}"#),
            Some(16)
        );
        assert_eq!(size(r#"{"components":{}}"#), None);
        assert_eq!(
            size(r#"{"components":{"minecraft:max_stack_size":0}}"#),
            None
        );
        assert_eq!(size("not json"), None);
    }

    #[test]
    fn reads_where_an_item_is_worn() {
        let worn = |equippable: &str| {
            let text = format!(
                r#"{{"components":{{"minecraft:max_stack_size":1,"minecraft:equippable":{equippable}}}}}"#
            );
            parse_item(&text).expect("item").worn
        };
        assert_eq!(
            worn(r#"{"slot":"head"}"#),
            Some(Worn {
                slot: EquipmentSlot::Head,
                by_use: true
            })
        );
        assert_eq!(
            worn(r#"{"slot":"offhand","swappable":false}"#),
            Some(Worn {
                slot: EquipmentSlot::OffHand,
                by_use: false
            })
        );
        assert_eq!(worn(r#"{"slot":"saddle"}"#), None, "not for players");
    }

    #[test]
    fn names_resolve_with_or_without_the_namespace() {
        let table = ItemTable::from_pairs(&[("minecraft:diamond_sword", 1)]);
        assert_eq!(table.max_stack("diamond_sword"), Some(1));
        assert_eq!(table.max_stack("minecraft:diamond_sword"), Some(1));
        assert_eq!(table.max_stack("minecraft:unknown"), None);
    }

    #[test]
    fn loads_a_report_directory() {
        let dir = std::env::temp_dir().join(format!("rustmc-items-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("ender_pearl.json"),
            r#"{"components":{"minecraft:max_stack_size":16}}"#,
        )
        .expect("write");
        std::fs::write(dir.join("notes.txt"), "ignored").expect("write");
        let table = ItemTable::load(&dir).expect("load");
        assert_eq!(table.max_stack("ender_pearl"), Some(16));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
