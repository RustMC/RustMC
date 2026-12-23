//! Species definitions, constants, dye/wool tables, and `Animal` state for
//! passive farm animals (`cow`, `pig`, `sheep`, `chicken`).
//!
//! Why: separating species metadata, bounds, food/sound tables, and state from
//! the AI tick loop keeps both files concise and readable.
//! Done: `AnimalKind`, `AnimalTypeIds`, `Animal`, wool/dye helpers, and
//! `weapon_damage`.
//! TODO: variants (cold/temperate/warm) and pig saddling.
//!
//! Sources: entity type IDs (`cow=30`, `pig=101`, `sheep=114`, `chicken=26`)
//! and sound names from Official Java 26.3 `registries.json`; bounds and food
//! rules from minecraft.wiki `Cow`, `Pig`, `Sheep`, `Chicken`.

use std::collections::BTreeMap;

use crate::server::ProtocolIds;
use crate::server::game::entity_files::ChunkPos;
use crate::server::game::harm::{Exposure, Frailty, MobBody, Protection, Shape};
use crate::storage::nbt::Tag;

/// Supported passive animal species.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnimalKind {
    Cow,
    Pig,
    Sheep,
    Chicken,
}

/// 16 vanilla dye/wool color names indexed by sheep `Color` (`0..=15`).
const WOOL_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

impl AnimalKind {
    pub const ALL: [Self; 4] = [Self::Cow, Self::Pig, Self::Sheep, Self::Chicken];

    pub fn entity_id_name(self) -> &'static str {
        match self {
            Self::Cow => "minecraft:cow",
            Self::Pig => "minecraft:pig",
            Self::Sheep => "minecraft:sheep",
            Self::Chicken => "minecraft:chicken",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Cow => "Cow",
            Self::Pig => "Pig",
            Self::Sheep => "Sheep",
            Self::Chicken => "Chicken",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        match short {
            "cow" => Some(Self::Cow),
            "pig" => Some(Self::Pig),
            "sheep" => Some(Self::Sheep),
            "chicken" => Some(Self::Chicken),
            _ => None,
        }
    }

    pub fn from_spawn_egg(item: &str) -> Option<Self> {
        match item {
            "minecraft:cow_spawn_egg" => Some(Self::Cow),
            "minecraft:pig_spawn_egg" => Some(Self::Pig),
            "minecraft:sheep_spawn_egg" => Some(Self::Sheep),
            "minecraft:chicken_spawn_egg" => Some(Self::Chicken),
            _ => None,
        }
    }

    pub fn max_health(self) -> f32 {
        match self {
            Self::Cow | Self::Pig => 10.0,
            Self::Sheep => 8.0,
            Self::Chicken => 4.0,
        }
    }

    pub fn bounds(self, baby: bool) -> (f64, f64) {
        let (hw, h) = match self {
            Self::Cow => (0.45, 1.4),
            Self::Pig => (0.45, 0.9),
            Self::Sheep => (0.45, 1.3),
            Self::Chicken => (0.2, 0.7),
        };
        if baby { (hw * 0.5, h * 0.5) } else { (hw, h) }
    }

    pub fn is_food(self, item: &str) -> bool {
        match self {
            Self::Cow | Self::Sheep => item == "minecraft:wheat",
            Self::Pig => matches!(
                item,
                "minecraft:carrot" | "minecraft:potato" | "minecraft:beetroot"
            ),
            Self::Chicken => matches!(
                item,
                "minecraft:wheat_seeds"
                    | "minecraft:melon_seeds"
                    | "minecraft:pumpkin_seeds"
                    | "minecraft:beetroot_seeds"
                    | "minecraft:torchflower_seeds"
                    | "minecraft:pitcher_pod"
            ),
        }
    }

    pub(super) fn ambient_sound(self) -> &'static str {
        match self {
            Self::Cow => "minecraft:entity.cow.ambient",
            Self::Pig => "minecraft:entity.pig.ambient",
            Self::Sheep => "minecraft:entity.sheep.ambient",
            Self::Chicken => "minecraft:entity.chicken.ambient",
        }
    }

    pub(super) fn hurt_sound(self) -> &'static str {
        match self {
            Self::Cow => "minecraft:entity.cow.hurt",
            Self::Pig => "minecraft:entity.pig.hurt",
            Self::Sheep => "minecraft:entity.sheep.hurt",
            Self::Chicken => "minecraft:entity.chicken.hurt",
        }
    }

    pub(super) fn death_sound(self) -> &'static str {
        match self {
            Self::Cow => "minecraft:entity.cow.death",
            Self::Pig => "minecraft:entity.pig.death",
            Self::Sheep => "minecraft:entity.sheep.death",
            Self::Chicken => "minecraft:entity.chicken.death",
        }
    }
}

/// Protocol entity-type IDs for passive animals resolved from `registries.json`.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::server::game) struct AnimalTypeIds {
    pub cow: Option<u32>,
    pub pig: Option<u32>,
    pub sheep: Option<u32>,
    pub chicken: Option<u32>,
}

impl AnimalTypeIds {
    pub fn from_ids(ids: &ProtocolIds) -> Self {
        Self {
            cow: ids.entity_type_id("minecraft:cow"),
            pig: ids.entity_type_id("minecraft:pig"),
            sheep: ids.entity_type_id("minecraft:sheep"),
            chicken: ids.entity_type_id("minecraft:chicken"),
        }
    }

    pub fn get(&self, kind: AnimalKind) -> Option<u32> {
        match kind {
            AnimalKind::Cow => self.cow,
            AnimalKind::Pig => self.pig,
            AnimalKind::Sheep => self.sheep,
            AnimalKind::Chicken => self.chicken,
        }
    }

    pub fn any_registered(&self) -> bool {
        self.cow.is_some() || self.pig.is_some() || self.sheep.is_some() || self.chicken.is_some()
    }
}

/// Maps `<color>_dye` item name to vanilla wool color byte (`0..=15`).
pub fn dye_color_of(item: &str) -> Option<u8> {
    let short = item.strip_prefix("minecraft:")?.strip_suffix("_dye")?;
    WOOL_COLORS
        .iter()
        .position(|&c| c == short)
        .map(|i| i as u8)
}

/// Maps wool color byte (`0..=15`) to its `minecraft:<color>_wool` item name.
pub fn wool_item_of(color: u8) -> String {
    let name = WOOL_COLORS
        .get(usize::from(color))
        .copied()
        .unwrap_or("white");
    format!("minecraft:{name}_wool")
}

/// One live passive animal entity in the world.
#[derive(Debug, Clone)]
pub(in crate::server::game) struct Animal {
    pub kind: AnimalKind,
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub health: f32,
    /// Negative while a baby (`-24000..0`), `0` once adult.
    pub age: i32,
    pub in_love_ticks: u32,
    pub breed_cooldown: u32,
    pub mate_ticks: u32,
    pub protection: Protection,
    pub exposure: Exposure,
    /// What those who see it were last told of that.
    pub shown: Exposure,
    pub panic_ticks: u32,
    pub panic_dir: [f64; 2],
    pub dying_ticks: Option<u32>,
    pub wander_target: Option<[f64; 2]>,
    pub idle_ticks: u32,
    pub ambient_ticks: u32,
    /// Sheep wool color (`0..=15`) and sheared flag.
    pub wool_color: u8,
    pub sheared: bool,
    /// Ticks until sheared sheep tries to graze grass to regrow wool.
    pub graze_ticks: u32,
    /// Ticks until adult chicken lays an egg.
    pub egg_ticks: u32,
    pub moved: bool,
    pub meta_dirty: bool,
    pub grew_up: bool,
    /// The tags it was read with; RustMC's own values replace theirs.
    pub other: BTreeMap<String, Tag>,
    /// The chunk whose entity file has it.
    pub saved_in: Option<ChunkPos>,
}

impl Animal {
    pub fn is_baby(&self) -> bool {
        self.age < 0
    }

    pub fn is_alive(&self) -> bool {
        self.dying_ticks.is_none() && self.health > 0.0
    }

    pub(in crate::server::game) fn bounds(&self) -> (f64, f64) {
        self.kind.bounds(self.is_baby())
    }

    /// The animal as the world finds it.
    pub(in crate::server::game) fn body(&self) -> MobBody {
        let (half_width, height) = self.bounds();
        MobBody {
            position: self.position,
            shape: Shape {
                half_width,
                height,
                eye_height: self.eye_height(),
            },
            on_ground: self.on_ground,
            frailty: Frailty {
                falls: self.kind != AnimalKind::Chicken,
                ..Frailty::default()
            },
            exposure: self.exposure,
        }
    }

    /// Height of the eyes above the feet.
    pub(in crate::server::game) fn eye_height(&self) -> f64 {
        let (grown, baby) = match self.kind {
            AnimalKind::Cow => (1.3, 0.69),
            AnimalKind::Pig => (0.765, 0.40625),
            AnimalKind::Sheep => (1.235, 0.65625),
            AnimalKind::Chicken => (0.644, 0.28125),
        };
        if self.is_baby() { baby } else { grown }
    }

    pub(super) fn distance_sq_to_eye(&self, eye: [f64; 3]) -> f64 {
        let (hw, h) = self.bounds();
        let cx = eye[0].clamp(self.position[0] - hw, self.position[0] + hw);
        let cy = eye[1].clamp(self.position[1], self.position[1] + h);
        let cz = eye[2].clamp(self.position[2] - hw, self.position[2] + hw);
        let dx = eye[0] - cx;
        let dy = eye[1] - cy;
        let dz = eye[2] - cz;
        dx * dx + dy * dy + dz * dz
    }

    #[cfg(test)]
    pub(super) fn new_for_test(
        kind: AnimalKind,
        entity_id: i32,
        position: [f64; 3],
        age: i32,
        wool_color: u8,
        sheared: bool,
    ) -> Self {
        Self {
            kind,
            entity_id,
            uuid: [entity_id as u8; 16],
            position,
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
            health: kind.max_health(),
            age,
            in_love_ticks: 0,
            breed_cooldown: 0,
            mate_ticks: 0,
            protection: Protection::default(),
            exposure: Exposure::of_mob(&BTreeMap::new(), position[1]),
            shown: Exposure::of_mob(&BTreeMap::new(), position[1]),
            panic_ticks: 0,
            panic_dir: [1.0, 0.0],
            dying_ticks: None,
            wander_target: None,
            idle_ticks: 0,
            ambient_ticks: 200,
            wool_color,
            sheared,
            graze_ticks: 100,
            egg_ticks: 6_000,
            moved: false,
            meta_dirty: false,
            grew_up: false,
            other: BTreeMap::new(),
            saved_in: None,
        }
    }
}

/// Base melee attack damage of a held item (vanilla values).
pub fn weapon_damage(item: Option<&str>) -> f32 {
    match item {
        Some("minecraft:wooden_sword" | "minecraft:golden_sword") => 4.0,
        Some("minecraft:stone_sword") => 5.0,
        Some("minecraft:iron_sword") => 6.0,
        Some("minecraft:diamond_sword") => 7.0,
        Some("minecraft:netherite_sword") => 8.0,
        Some("minecraft:wooden_axe" | "minecraft:golden_axe") => 7.0,
        Some("minecraft:stone_axe" | "minecraft:iron_axe" | "minecraft:diamond_axe") => 9.0,
        Some("minecraft:netherite_axe") => 10.0,
        Some("minecraft:trident") => 9.0,
        Some("minecraft:mace") => 6.0,
        Some(name) if name.ends_with("_pickaxe") => 4.0,
        Some(name) if name.ends_with("_shovel") => 3.5,
        _ => 1.0,
    }
}
