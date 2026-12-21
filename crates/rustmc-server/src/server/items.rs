//! The item facts the server needs from the official data reports: stack sizes,
//! durability, wearable slots, tool mining rules, food values, and consumables.
//!
//! Why: commands, digging, durability, and eating must match vanilla's per-item
//! components from the official 26.3 reports rather than hard-coded guesses.
//! Done: `max_stack_size`, `max_damage`, `equippable`, `tool`, `food`,
//! `consumable`, and `use_remainder` from every per-item component report.
//! TODO: weapon attributes, and the effects of potions and other items that are
//! not food. Fuel burn times are in `recipes::fuels`.
//!
//! Source: the official 26.3 data generator's
//! `reports/minecraft/components/item/<name>.json`.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::vanilla::feature::BlockTags;
use crate::world::container::EquipmentSlot;

/// Default consume duration in seconds when `minecraft:consumable` omits
/// `consume_seconds` (1.6 seconds = 32 ticks).
const DEFAULT_CONSUME_SECONDS: f32 = 1.6;
/// Game ticks per second used to convert `consume_seconds` to ticks.
const TICKS_PER_SECOND: f32 = 20.0;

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

/// Block matcher inside a `minecraft:tool` rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockSelector {
    /// Block tag without the leading `#` (e.g. `minecraft:mineable/pickaxe`).
    Tag(String),
    /// One or more literal block identifiers.
    Blocks(Vec<String>),
}

impl BlockSelector {
    fn matches(&self, block: &str, tags: &BlockTags) -> bool {
        match self {
            Self::Tag(tag) => tags.contains(tag, block),
            Self::Blocks(list) => list.iter().any(|entry| entry == block),
        }
    }
}

/// One rule inside `minecraft:tool.rules`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolRule {
    pub blocks: BlockSelector,
    pub speed: Option<f32>,
    pub correct_for_drops: Option<bool>,
}

/// Mining behavior loaded from the `minecraft:tool` item component.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInfo {
    pub rules: Vec<ToolRule>,
    pub default_mining_speed: f32,
    pub damage_per_block: u32,
    pub can_destroy_blocks_in_creative: bool,
}

impl ToolInfo {
    /// Mining speed multiplier of this tool on `block` (first matching rule with
    /// a `speed`, or `default_mining_speed`).
    pub fn mining_speed(&self, block: &str, tags: &BlockTags) -> f32 {
        for rule in &self.rules {
            if let Some(speed) = rule.speed
                && rule.blocks.matches(block, tags)
            {
                return speed;
            }
        }
        self.default_mining_speed
    }

    /// Whether this tool satisfies `correct_for_drops` on `block` (first
    /// matching rule with `correct_for_drops`, or `false`).
    pub fn is_correct_for_drops(&self, block: &str, tags: &BlockTags) -> bool {
        for rule in &self.rules {
            if let Some(correct) = rule.correct_for_drops
                && rule.blocks.matches(block, tags)
            {
                return correct;
            }
        }
        false
    }
}

/// Food stats loaded from the `minecraft:food` item component.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoodInfo {
    pub nutrition: u32,
    pub saturation: f32,
    pub can_always_eat: bool,
}

/// Consumable properties loaded from `minecraft:consumable`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConsumableInfo {
    pub consume_ticks: u32,
    pub animation: String,
    pub sound: String,
    pub has_consume_particles: bool,
    /// Names of any `on_consume_effects` declared in the report (for reporting
    /// when status effects are not yet implemented).
    pub effect_descriptions: Vec<String>,
}

/// How an arm swing with an item looks: the `minecraft:attack_animation`
/// (attacking or punching) and `minecraft:interact_animation` (using or
/// placing) components, sent in `Swing Animation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwingAnimation {
    /// Wire id of the animation type.
    pub kind: u32,
    /// Length of the swing in ticks.
    pub duration: u32,
}

impl SwingAnimation {
    /// What an empty component (`{}`, every item but the spears) swings
    /// like: measured on official 26.3 as type 1 for 6 ticks with an empty
    /// hand, a diamond sword and stone (docs/PROVENANCE.md).
    pub const DEFAULT: Self = Self {
        kind: 1,
        duration: 6,
    };

    /// Animation type names in the item reports and their wire ids,
    /// measured on official 26.3 (a wooden spear, `stab` for 13 ticks,
    /// swings as type 2 for 13 ticks).
    const TYPES: [(&'static str, u32); 1] = [("stab", 2)];

    /// Reads one animation component; fields it leaves out take the
    /// defaults. `None` for a type name or duration RustMC cannot send.
    fn parse(component: Option<&serde_json::Value>) -> Option<Self> {
        let Some(component) = component else {
            return Some(Self::DEFAULT);
        };
        let fields = component.as_object()?;
        let kind = match fields.get("type") {
            None => Self::DEFAULT.kind,
            Some(name) => {
                let name = name.as_str()?;
                Self::TYPES
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map(|(_, id)| *id)?
            }
        };
        let duration = match fields.get("duration") {
            None => Self::DEFAULT.duration,
            Some(ticks) => u32::try_from(ticks.as_u64()?).ok()?,
        };
        Some(Self { kind, duration })
    }
}

/// What the server knows about one item.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    max_stack: u16,
    max_damage: Option<u32>,
    worn: Option<Worn>,
    tool: Option<ToolInfo>,
    food: Option<FoodInfo>,
    consumable: Option<ConsumableInfo>,
    use_remainder: Option<String>,
    /// The burn time and speed providers of `minecraft:cooking_fuel`.
    cooking_fuel: Option<(String, String)>,
    attack_animation: SwingAnimation,
    interact_animation: SwingAnimation,
}

#[cfg(test)]
impl Item {
    /// An item with only a stack size, for tests.
    fn with_stack(max_stack: u16) -> Self {
        Self {
            max_stack,
            max_damage: None,
            worn: None,
            tool: None,
            food: None,
            consumable: None,
            use_remainder: None,
            cooking_fuel: None,
            attack_animation: SwingAnimation::DEFAULT,
            interact_animation: SwingAnimation::DEFAULT,
        }
    }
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
            let item =
                parse_item(&text).map_err(|what| ItemTableError::Malformed(path.clone(), what))?;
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

    /// The `minecraft:tool` component of `item`, if it is a tool.
    pub fn tool(&self, item: &str) -> Option<&ToolInfo> {
        self.lookup(item)?.tool.as_ref()
    }

    /// The `minecraft:food` component of `item`, if it is food.
    pub fn food(&self, item: &str) -> Option<FoodInfo> {
        self.lookup(item)?.food
    }

    /// The `minecraft:consumable` component of `item`, if it can be consumed.
    pub fn consumable(&self, item: &str) -> Option<&ConsumableInfo> {
        self.lookup(item)?.consumable.as_ref()
    }

    /// The item left behind when consuming `item` (`minecraft:use_remainder`),
    /// such as `minecraft:bowl` or `minecraft:glass_bottle`.
    pub fn use_remainder(&self, item: &str) -> Option<&str> {
        self.lookup(item)?.use_remainder.as_deref()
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
            cooking_fuel: Some((time.to_owned(), speed.to_owned())),
            ..Item::with_stack(64)
        };
        Self {
            items: HashMap::from([(name.to_owned(), item)]),
        }
    }

    /// How an attack or punch with `item` swings; an empty hand or an
    /// unknown item swings with the default.
    pub fn attack_animation(&self, item: Option<&str>) -> SwingAnimation {
        item.and_then(|item| self.lookup(item))
            .map_or(SwingAnimation::DEFAULT, |item| item.attack_animation)
    }

    /// How using or placing `item` swings; an empty hand or an unknown item
    /// swings with the default.
    pub fn interact_animation(&self, item: Option<&str>) -> SwingAnimation {
        item.and_then(|item| self.lookup(item))
            .map_or(SwingAnimation::DEFAULT, |item| item.interact_animation)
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
                    let item = Item::with_stack(*max_stack);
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
                        max_damage: *max_damage,
                        ..Item::with_stack(*max_stack)
                    };
                    ((*name).to_owned(), item)
                })
                .collect(),
        }
    }
}

fn parse_tool(tool: &serde_json::Value) -> Option<ToolInfo> {
    let mut rules = Vec::new();
    if let Some(arr) = tool.get("rules").and_then(serde_json::Value::as_array) {
        for r in arr {
            let blocks = match r.get("blocks")? {
                serde_json::Value::String(s) => {
                    if let Some(tag) = s.strip_prefix('#') {
                        BlockSelector::Tag(tag.to_owned())
                    } else {
                        BlockSelector::Blocks(vec![s.clone()])
                    }
                }
                serde_json::Value::Array(list) => BlockSelector::Blocks(
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                ),
                _ => continue,
            };
            let speed = r
                .get("speed")
                .and_then(serde_json::Value::as_f64)
                .map(|v| v as f32);
            let correct_for_drops = r
                .get("correct_for_drops")
                .and_then(serde_json::Value::as_bool);
            rules.push(ToolRule {
                blocks,
                speed,
                correct_for_drops,
            });
        }
    }
    let default_mining_speed = tool
        .get("default_mining_speed")
        .and_then(serde_json::Value::as_f64)
        .map_or(1.0, |v| v as f32);
    let damage_per_block = tool
        .get("damage_per_block")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(1);
    let can_destroy_blocks_in_creative = tool
        .get("can_destroy_blocks_in_creative")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    Some(ToolInfo {
        rules,
        default_mining_speed,
        damage_per_block,
        can_destroy_blocks_in_creative,
    })
}

fn parse_food(food: &serde_json::Value) -> Option<FoodInfo> {
    let nutrition = u32::try_from(food.get("nutrition")?.as_u64()?).ok()?;
    let saturation = food.get("saturation")?.as_f64()? as f32;
    let can_always_eat = food
        .get("can_always_eat")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    Some(FoodInfo {
        nutrition,
        saturation,
        can_always_eat,
    })
}

fn parse_consumable(cons: &serde_json::Value) -> ConsumableInfo {
    let seconds = cons
        .get("consume_seconds")
        .and_then(serde_json::Value::as_f64)
        .map_or(DEFAULT_CONSUME_SECONDS, |v| v as f32);
    let consume_ticks = (seconds * TICKS_PER_SECOND).round().max(0.0) as u32;
    let animation = cons
        .get("animation")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("eat")
        .to_owned();
    let sound = cons
        .get("sound")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("minecraft:entity.generic.eat")
        .to_owned();
    let has_consume_particles = cons
        .get("has_consume_particles")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let mut effect_descriptions = Vec::new();
    if let Some(arr) = cons
        .get("on_consume_effects")
        .and_then(serde_json::Value::as_array)
    {
        for entry in arr {
            if let Some(kind) = entry.get("type").and_then(serde_json::Value::as_str) {
                effect_descriptions.push(kind.to_owned());
            }
        }
    }
    ConsumableInfo {
        consume_ticks,
        animation,
        sound,
        has_consume_particles,
        effect_descriptions,
    }
}

/// Reads one item report; the error names the component that is missing
/// or malformed.
fn parse_item(text: &str) -> Result<Item, &'static str> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| "JSON")?;
    let components = value.get("components").ok_or("components")?;
    let max_stack = components
        .get("minecraft:max_stack_size")
        .and_then(serde_json::Value::as_u64)
        .and_then(|size| u16::try_from(size).ok())
        .filter(|size| *size > 0)
        .ok_or("max_stack_size")?;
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
    let tool = components.get("minecraft:tool").and_then(parse_tool);
    let food = components.get("minecraft:food").and_then(parse_food);
    let consumable = components.get("minecraft:consumable").map(parse_consumable);
    let use_remainder = components
        .get("minecraft:use_remainder")
        .and_then(|r| r.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let cooking_fuel = components.get("minecraft:cooking_fuel").and_then(|fuel| {
        let provider = |key| fuel.get(key)?.as_str().map(str::to_owned);
        Some((provider("burn_time")?, provider("speed_multiplier")?))
    });
    let attack_animation = SwingAnimation::parse(components.get("minecraft:attack_animation"))
        .ok_or("attack_animation")?;
    let interact_animation = SwingAnimation::parse(components.get("minecraft:interact_animation"))
        .ok_or("interact_animation")?;
    Ok(Item {
        max_stack,
        max_damage,
        worn,
        tool,
        food,
        consumable,
        use_remainder,
        cooking_fuel,
        attack_animation,
        interact_animation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_stack_size_component_and_rejects_reports_without_it() {
        let size = |text| parse_item(text).ok().map(|item| item.max_stack);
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

    #[test]
    fn swing_animations_come_from_the_item_report() {
        let item = |components: &str| {
            parse_item(&format!(
                r#"{{"components":{{"minecraft:max_stack_size":1{components}}}}}"#
            ))
        };
        // Every item but the spears has empty components: the default.
        let plain = item(r#","minecraft:attack_animation":{},"minecraft:interact_animation":{}"#)
            .expect("plain");
        assert_eq!(plain.attack_animation, SwingAnimation::DEFAULT);
        assert_eq!(plain.interact_animation, SwingAnimation::DEFAULT);
        // The official iron spear report; measured as type 2 for 19 ticks.
        let spear =
            item(r#","minecraft:attack_animation":{"duration":19,"type":"stab"}"#).expect("spear");
        assert_eq!(
            spear.attack_animation,
            SwingAnimation {
                kind: 2,
                duration: 19
            }
        );
        assert_eq!(spear.interact_animation, SwingAnimation::DEFAULT);
        // A type RustMC has no wire id for is a load error, not a guess.
        assert_eq!(
            item(r#","minecraft:attack_animation":{"type":"spin"}"#).err(),
            Some("attack_animation")
        );
    }
}
