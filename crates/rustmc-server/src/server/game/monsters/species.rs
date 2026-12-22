//! Species definitions, stats, sound tables, and `Monster` state for hostile
//! Overworld monsters (`zombie`, `skeleton`, `spider`, `creeper`).
//!
//! Why: separating species metadata and state from the AI tick loop keeps both
//! files focused and well under the line-count limit.
//! Done: `MonsterKind`, `MonsterTypeIds`, and `Monster`.
//! TODO: mob variants (husk, stray, cave spider) and baby zombies.
//!
//! Sources: entity type IDs (`zombie=154`, `skeleton=118`, `spider=127`,
//! `creeper=32`, `arrow=6`) and sound names from Official Java 26.3
//! `reports/registries.json`; bounds and damage values from minecraft.wiki.

use std::collections::BTreeMap;

use super::ARROW_ENTITY_TYPE;
use crate::server::ProtocolIds;
use crate::server::game::combat::Difficulty;
use crate::server::game::entity_files::ChunkPos;
use crate::server::game::harm::{Exposure, Frailty, MobBody, Protection, Shape};
use crate::storage::nbt::Tag;

/// Supported Overworld hostile monster species.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MonsterKind {
    Zombie,
    Skeleton,
    Spider,
    Creeper,
}

impl MonsterKind {
    pub const ALL: [Self; 4] = [Self::Zombie, Self::Skeleton, Self::Spider, Self::Creeper];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Zombie => "Zombie",
            Self::Skeleton => "Skeleton",
            Self::Spider => "Spider",
            Self::Creeper => "Creeper",
        }
    }

    /// Its name in the entity-type registry.
    pub fn entity_id_name(self) -> &'static str {
        match self {
            Self::Zombie => "minecraft:zombie",
            Self::Skeleton => "minecraft:skeleton",
            Self::Spider => "minecraft:spider",
            Self::Creeper => "minecraft:creeper",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        match short {
            "zombie" => Some(Self::Zombie),
            "skeleton" => Some(Self::Skeleton),
            "spider" => Some(Self::Spider),
            "creeper" => Some(Self::Creeper),
            _ => None,
        }
    }

    pub fn from_spawn_egg(item: &str) -> Option<Self> {
        match item {
            "minecraft:zombie_spawn_egg" => Some(Self::Zombie),
            "minecraft:skeleton_spawn_egg" => Some(Self::Skeleton),
            "minecraft:spider_spawn_egg" => Some(Self::Spider),
            "minecraft:creeper_spawn_egg" => Some(Self::Creeper),
            _ => None,
        }
    }

    pub fn max_health(self) -> f32 {
        match self {
            Self::Spider => 16.0,
            Self::Zombie | Self::Skeleton | Self::Creeper => 20.0,
        }
    }

    pub fn bounds(self) -> (f64, f64) {
        match self {
            Self::Zombie => (0.3, 1.95),
            Self::Skeleton => (0.3, 1.99),
            Self::Spider => (0.7, 0.9),
            Self::Creeper => (0.3, 1.7),
        }
    }

    /// Height of the eyes above the feet.
    pub(in crate::server::game) fn eye_height(self) -> f64 {
        match self {
            Self::Zombie | Self::Skeleton => 1.74,
            Self::Spider => 0.65,
            Self::Creeper => 1.445,
        }
    }

    /// Armor points it has without wearing any.
    pub(super) fn armor(self) -> f32 {
        match self {
            Self::Zombie => 2.0,
            Self::Skeleton | Self::Spider | Self::Creeper => 0.0,
        }
    }

    pub(super) fn chase_range(self) -> f64 {
        match self {
            Self::Zombie => 35.0,
            Self::Skeleton | Self::Spider | Self::Creeper => 16.0,
        }
    }

    pub(super) fn move_speed(self) -> f64 {
        match self {
            Self::Zombie => 0.115,
            Self::Skeleton => 0.12,
            Self::Spider => 0.15,
            Self::Creeper => 0.12,
        }
    }

    pub(super) fn melee_damage(self, difficulty: Difficulty) -> f32 {
        match (self, difficulty) {
            (_, Difficulty::Peaceful) => 0.0,
            (Self::Zombie, Difficulty::Easy) => 2.5,
            (Self::Zombie, Difficulty::Normal) => 3.0,
            (Self::Zombie, Difficulty::Hard) => 4.5,
            (Self::Spider, Difficulty::Easy | Difficulty::Normal) => 2.0,
            (Self::Spider, Difficulty::Hard) => 3.0,
            _ => 2.0,
        }
    }

    fn frailty(self) -> Frailty {
        let undead = matches!(self, Self::Zombie | Self::Skeleton);
        Frailty {
            falls: true,
            drowns: !undead,
            freezes: self != Self::Skeleton,
            burns_in_sunlight: undead,
        }
    }

    pub(super) fn ambient_sound(self) -> Option<&'static str> {
        match self {
            Self::Zombie => Some("minecraft:entity.zombie.ambient"),
            Self::Skeleton => Some("minecraft:entity.skeleton.ambient"),
            Self::Spider => Some("minecraft:entity.spider.ambient"),
            Self::Creeper => None,
        }
    }

    pub(super) fn hurt_sound(self) -> &'static str {
        match self {
            Self::Zombie => "minecraft:entity.zombie.hurt",
            Self::Skeleton => "minecraft:entity.skeleton.hurt",
            Self::Spider => "minecraft:entity.spider.hurt",
            Self::Creeper => "minecraft:entity.creeper.hurt",
        }
    }

    pub(super) fn death_sound(self) -> &'static str {
        match self {
            Self::Zombie => "minecraft:entity.zombie.death",
            Self::Skeleton => "minecraft:entity.skeleton.death",
            Self::Spider => "minecraft:entity.spider.death",
            Self::Creeper => "minecraft:entity.creeper.death",
        }
    }
}

/// Protocol entity-type IDs for hostile monsters & arrows resolved from `registries.json`.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::server::game) struct MonsterTypeIds {
    pub zombie: Option<u32>,
    pub skeleton: Option<u32>,
    pub spider: Option<u32>,
    pub creeper: Option<u32>,
    pub arrow: Option<u32>,
}

impl MonsterTypeIds {
    pub fn from_ids(ids: &ProtocolIds) -> Self {
        Self {
            zombie: ids.entity_type_id("minecraft:zombie"),
            skeleton: ids.entity_type_id("minecraft:skeleton"),
            spider: ids.entity_type_id("minecraft:spider"),
            creeper: ids.entity_type_id("minecraft:creeper"),
            arrow: ids.entity_type_id(ARROW_ENTITY_TYPE),
        }
    }

    pub fn get(&self, kind: MonsterKind) -> Option<u32> {
        match kind {
            MonsterKind::Zombie => self.zombie,
            MonsterKind::Skeleton => self.skeleton,
            MonsterKind::Spider => self.spider,
            MonsterKind::Creeper => self.creeper,
        }
    }

    pub fn any_registered(&self) -> bool {
        self.zombie.is_some()
            || self.skeleton.is_some()
            || self.spider.is_some()
            || self.creeper.is_some()
    }
}

/// One live hostile monster entity in the world.
#[derive(Debug, Clone)]
pub(in crate::server::game) struct Monster {
    pub kind: MonsterKind,
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub health: f32,
    pub protection: Protection,
    pub attack_cooldown: u32,
    pub dying_ticks: Option<u32>,
    pub exposure: Exposure,
    /// What those who see it were last told of that.
    pub shown: Exposure,
    pub swelling: bool,
    pub swell_changed: bool,
    /// How long the bow has been drawn, if it is up.
    pub bow_ticks: Option<u32>,
    pub bow_changed: bool,
    pub fuse_ticks: u32,
    pub provoked_ticks: u32,
    /// Ticks since a player was near or hurt it.
    pub left_alone_ticks: u32,
    pub wander_target: Option<[f64; 2]>,
    pub idle_ticks: u32,
    pub ambient_ticks: u32,
    pub moved: bool,
    pub meta_dirty: bool,
    /// The tags it was read with; RustMC's own values replace theirs.
    pub other: BTreeMap<String, Tag>,
    /// The chunk whose entity file has it.
    pub saved_in: Option<ChunkPos>,
}

impl Monster {
    pub fn is_alive(&self) -> bool {
        self.dying_ticks.is_none() && self.health > 0.0
    }

    /// The monster as the world finds it.
    pub(in crate::server::game) fn body(&self) -> MobBody {
        let (half_width, height) = self.kind.bounds();
        MobBody {
            position: self.position,
            shape: Shape {
                half_width,
                height,
                eye_height: self.kind.eye_height(),
            },
            on_ground: self.on_ground,
            frailty: self.kind.frailty(),
            exposure: self.exposure,
        }
    }

    pub(super) fn distance_sq_to_eye(&self, eye: [f64; 3]) -> f64 {
        let (hw, h) = self.kind.bounds();
        let cx = eye[0].clamp(self.position[0] - hw, self.position[0] + hw);
        let cy = eye[1].clamp(self.position[1], self.position[1] + h);
        let cz = eye[2].clamp(self.position[2] - hw, self.position[2] + hw);
        (eye[0] - cx).powi(2) + (eye[1] - cy).powi(2) + (eye[2] - cz).powi(2)
    }

    #[cfg(test)]
    pub(super) fn new_for_test(kind: MonsterKind, entity_id: i32, position: [f64; 3]) -> Self {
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
            protection: Protection::default(),
            attack_cooldown: 0,
            dying_ticks: None,
            exposure: Exposure::of_mob(&BTreeMap::new(), position[1]),
            shown: Exposure::of_mob(&BTreeMap::new(), position[1]),
            swelling: false,
            swell_changed: false,
            bow_ticks: None,
            bow_changed: false,
            fuse_ticks: 0,
            provoked_ticks: 0,
            left_alone_ticks: 0,
            wander_target: None,
            idle_ticks: 0,
            ambient_ticks: 200,
            moved: false,
            meta_dirty: false,
            other: BTreeMap::new(),
            saved_in: None,
        }
    }
}
