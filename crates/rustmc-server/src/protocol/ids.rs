//! Protocol numeric ID lookups for Java Edition 26.3 (protocol 777).
//!
//! Why: packets carry numbers for items and enchantments, and saved files carry
//! names; the numbers belong to Mojang's data and are read from it.
//!
//! Static built-in registries (`minecraft:item`, `minecraft:data_component_type`,
//! `minecraft:potion`, `minecraft:mob_effect`) are loaded from the official
//! server's `reports/registries.json`.
//!
//! Data-driven synchronized registries (`minecraft:enchantment`,
//! `minecraft:trim_pattern`, `minecraft:trim_material`, `minecraft:instrument`)
//! derive their 0-based network IDs from the entry order in [`RegistryManifest`],
//! matching the configuration phase `Registry Data` packets sent by
//! `crate::discovery_java::registry_data` (see `Java Edition protocol/Registries`
//! revision 3886333: "The ordering of the entries in the Entries array defines
//! the numeric IDs that they will be assigned to, starting from 0 and counting
//! upwards.").

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::registry_manifest::RegistryManifest;

/// Maximum `reports/registries.json` payload size accepted when loading static IDs.
pub const MAX_REGISTRIES_JSON_BYTES: usize = 16 * 1024 * 1024;

const REGISTRY_ITEM: &str = "minecraft:item";
const REGISTRY_DATA_COMPONENT_TYPE: &str = "minecraft:data_component_type";
const REGISTRY_POTION: &str = "minecraft:potion";
const REGISTRY_MOB_EFFECT: &str = "minecraft:mob_effect";
const REGISTRY_ENTITY_TYPE: &str = "minecraft:entity_type";
const REGISTRY_ATTRIBUTE: &str = "minecraft:attribute";
const REGISTRY_SOUND_EVENT: &str = "minecraft:sound_event";
const REGISTRY_MENU: &str = "minecraft:menu";
const REGISTRY_BLOCK: &str = "minecraft:block";
const REGISTRY_BLOCK_ENTITY_TYPE: &str = "minecraft:block_entity_type";
/// Registries whose ids the recipe book sends.
pub const RECIPE_DISPLAY: &str = "minecraft:recipe_display";
pub const SLOT_DISPLAY: &str = "minecraft:slot_display";
pub const RECIPE_BOOK_CATEGORY: &str = "minecraft:recipe_book_category";
const RECIPE_BOOK_REGISTRIES: [&str; 3] = [RECIPE_DISPLAY, SLOT_DISPLAY, RECIPE_BOOK_CATEGORY];
const REGISTRY_PARTICLE_TYPE: &str = "minecraft:particle_type";

const REGISTRY_ENCHANTMENT: &str = "minecraft:enchantment";
const REGISTRY_TRIM_PATTERN: &str = "minecraft:trim_pattern";
const REGISTRY_TRIM_MATERIAL: &str = "minecraft:trim_material";
const REGISTRY_INSTRUMENT: &str = "minecraft:instrument";
const REGISTRY_DAMAGE_TYPE: &str = "minecraft:damage_type";
/// Registry of the chat types.
const REGISTRY_CHAT_TYPE: &str = "minecraft:chat_type";

/// Errors encountered while loading or validating `reports/registries.json`.
#[derive(Debug)]
pub enum ProtocolIdsError {
    /// Reading `reports/registries.json` failed.
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    /// Parsing `reports/registries.json` as JSON failed.
    Json {
        file: PathBuf,
        source: serde_json::Error,
    },
    /// Top-level structure or size of `reports/registries.json` is invalid.
    InvalidFormat { file: PathBuf, message: String },
    /// A required static registry is absent from `reports/registries.json`.
    MissingRegistry {
        file: PathBuf,
        registry: &'static str,
    },
    /// A required static registry has malformed or duplicate entries.
    InvalidRegistry {
        file: PathBuf,
        registry: &'static str,
        message: String,
    },
}

impl fmt::Display for ProtocolIdsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { file, source } => {
                write!(
                    f,
                    "cannot read registries report {}: {source}",
                    file.display()
                )
            }
            Self::Json { file, source } => {
                write!(
                    f,
                    "cannot parse registries report {}: {source}",
                    file.display()
                )
            }
            Self::InvalidFormat { file, message } => {
                write!(f, "invalid registries report {}: {message}", file.display())
            }
            Self::MissingRegistry { file, registry } => {
                write!(
                    f,
                    "registries report {} is missing required registry `{registry}`",
                    file.display()
                )
            }
            Self::InvalidRegistry {
                file,
                registry,
                message,
            } => {
                write!(
                    f,
                    "invalid registry `{registry}` in {}: {message}",
                    file.display()
                )
            }
        }
    }
}

impl Error for ProtocolIdsError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json { source, .. } => Some(source),
            Self::InvalidFormat { .. }
            | Self::MissingRegistry { .. }
            | Self::InvalidRegistry { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RegistryLookup {
    name_to_id: BTreeMap<String, u32>,
    id_to_name: BTreeMap<u32, String>,
}

impl RegistryLookup {
    fn parse(
        file: &Path,
        registry: &'static str,
        value: Option<&Value>,
    ) -> Result<Self, ProtocolIdsError> {
        let obj = value.ok_or_else(|| ProtocolIdsError::MissingRegistry {
            file: file.to_path_buf(),
            registry,
        })?;
        let entries = obj
            .get("entries")
            .and_then(Value::as_object)
            .ok_or_else(|| ProtocolIdsError::InvalidRegistry {
                file: file.to_path_buf(),
                registry,
                message: "missing `entries` JSON object".to_owned(),
            })?;

        let mut name_to_id = BTreeMap::new();
        let mut id_to_name = BTreeMap::new();
        for (name, entry) in entries {
            if name.is_empty() {
                return Err(ProtocolIdsError::InvalidRegistry {
                    file: file.to_path_buf(),
                    registry,
                    message: "empty entry name".to_owned(),
                });
            }
            let raw_id = entry
                .get("protocol_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| ProtocolIdsError::InvalidRegistry {
                    file: file.to_path_buf(),
                    registry,
                    message: format!(
                        "entry `{name}` is missing a non-negative integer `protocol_id`"
                    ),
                })?;
            if raw_id > i32::MAX as u64 {
                return Err(ProtocolIdsError::InvalidRegistry {
                    file: file.to_path_buf(),
                    registry,
                    message: format!("entry `{name}` protocol_id {raw_id} exceeds i32::MAX"),
                });
            }
            let id = raw_id as u32;
            if let Some(previous) = id_to_name.insert(id, name.clone()) {
                return Err(ProtocolIdsError::InvalidRegistry {
                    file: file.to_path_buf(),
                    registry,
                    message: format!(
                        "duplicate protocol_id {id} shared by `{previous}` and `{name}`"
                    ),
                });
            }
            name_to_id.insert(name.clone(), id);
        }

        Ok(Self {
            name_to_id,
            id_to_name,
        })
    }

    fn id(&self, name: &str) -> Option<u32> {
        self.name_to_id.get(name).copied()
    }

    fn name(&self, id: u32) -> Option<&str> {
        self.id_to_name.get(&id).map(String::as_str)
    }

    fn len(&self) -> usize {
        self.name_to_id.len()
    }
}

/// Static Java Edition protocol IDs loaded from `reports/registries.json` for
/// items, data component types, potions, and mob effects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProtocolIds {
    items: RegistryLookup,
    component_types: RegistryLookup,
    potions: RegistryLookup,
    mob_effects: RegistryLookup,
    entity_types: RegistryLookup,
    attributes: RegistryLookup,
    sound_events: RegistryLookup,
    menus: RegistryLookup,
    blocks: RegistryLookup,
    block_entity_types: RegistryLookup,
    /// The registries the recipe book needs, by name.
    recipe_book: Vec<(&'static str, RegistryLookup)>,
    particle_types: RegistryLookup,
}

impl ProtocolIds {
    /// Loads `reports/registries.json` under `root`, retaining
    /// `minecraft:item`, `minecraft:data_component_type`, `minecraft:potion`,
    /// and `minecraft:mob_effect`.
    pub fn load(root: &Path) -> Result<Self, ProtocolIdsError> {
        Self::load_file(&root.join("reports").join("registries.json"))
    }

    /// Loads a `registries.json` report from an explicit path.
    pub fn load_file(file: &Path) -> Result<Self, ProtocolIdsError> {
        let file = file.to_path_buf();
        let handle = File::open(&file).map_err(|source| ProtocolIdsError::Io {
            file: file.clone(),
            source,
        })?;
        let mut raw = String::new();
        handle
            .take(MAX_REGISTRIES_JSON_BYTES as u64 + 1)
            .read_to_string(&mut raw)
            .map_err(|source| ProtocolIdsError::Io {
                file: file.clone(),
                source,
            })?;
        if raw.len() > MAX_REGISTRIES_JSON_BYTES {
            return Err(ProtocolIdsError::InvalidFormat {
                file,
                message: format!(
                    "file exceeds maximum supported size of {MAX_REGISTRIES_JSON_BYTES} bytes"
                ),
            });
        }
        Self::from_json_str(&file, &raw)
    }

    /// Parses a `registries.json` document from `input`, attributing any errors to `file`.
    pub fn from_json_str(file: &Path, input: &str) -> Result<Self, ProtocolIdsError> {
        let parsed: Value =
            serde_json::from_str(input).map_err(|source| ProtocolIdsError::Json {
                file: file.to_path_buf(),
                source,
            })?;
        let root_obj = parsed
            .as_object()
            .ok_or_else(|| ProtocolIdsError::InvalidFormat {
                file: file.to_path_buf(),
                message: "top-level value must be a JSON object".to_owned(),
            })?;

        let items = RegistryLookup::parse(file, REGISTRY_ITEM, root_obj.get(REGISTRY_ITEM))?;
        let component_types = RegistryLookup::parse(
            file,
            REGISTRY_DATA_COMPONENT_TYPE,
            root_obj.get(REGISTRY_DATA_COMPONENT_TYPE),
        )?;
        let potions = RegistryLookup::parse(file, REGISTRY_POTION, root_obj.get(REGISTRY_POTION))?;
        let mob_effects =
            RegistryLookup::parse(file, REGISTRY_MOB_EFFECT, root_obj.get(REGISTRY_MOB_EFFECT))?;
        let entity_types = RegistryLookup::parse(
            file,
            REGISTRY_ENTITY_TYPE,
            root_obj.get(REGISTRY_ENTITY_TYPE),
        )?;
        let attributes =
            RegistryLookup::parse(file, REGISTRY_ATTRIBUTE, root_obj.get(REGISTRY_ATTRIBUTE))?;
        let sound_events = match root_obj.get(REGISTRY_SOUND_EVENT) {
            Some(value) => RegistryLookup::parse(file, REGISTRY_SOUND_EVENT, Some(value))?,
            None => RegistryLookup::default(),
        };
        let menus = match root_obj.get(REGISTRY_MENU) {
            Some(value) => RegistryLookup::parse(file, REGISTRY_MENU, Some(value))?,
            None => RegistryLookup::default(),
        };
        let blocks = match root_obj.get(REGISTRY_BLOCK) {
            Some(value) => RegistryLookup::parse(file, REGISTRY_BLOCK, Some(value))?,
            None => RegistryLookup::default(),
        };
        let block_entity_types = match root_obj.get(REGISTRY_BLOCK_ENTITY_TYPE) {
            Some(value) => RegistryLookup::parse(file, REGISTRY_BLOCK_ENTITY_TYPE, Some(value))?,
            None => RegistryLookup::default(),
        };

        let mut recipe_book = Vec::new();
        for registry in RECIPE_BOOK_REGISTRIES {
            if let Some(value) = root_obj.get(registry) {
                recipe_book.push((
                    registry,
                    RegistryLookup::parse(file, registry, Some(value))?,
                ));
            }
        }
        let particle_types = match root_obj.get(REGISTRY_PARTICLE_TYPE) {
            Some(value) => RegistryLookup::parse(file, REGISTRY_PARTICLE_TYPE, Some(value))?,
            None => RegistryLookup::default(),
        };

        Ok(Self {
            recipe_book,
            items,
            component_types,
            potions,
            mob_effects,
            entity_types,
            attributes,
            sound_events,
            menus,
            blocks,
            block_entity_types,
            particle_types,
        })
    }

    /// Returns the `minecraft:item` protocol ID for `name`.
    #[must_use]
    pub fn item_id(&self, name: &str) -> Option<u32> {
        self.items.id(name)
    }

    /// Returns the `minecraft:entity_type` protocol ID for `name`.
    #[must_use]
    pub fn entity_type_id(&self, name: &str) -> Option<u32> {
        self.entity_types.id(name)
    }

    /// Returns the `minecraft:particle_type` protocol ID for `name`.
    #[must_use]
    pub fn particle_type_id(&self, name: &str) -> Option<u32> {
        self.particle_types.id(name)
    }

    /// Returns the `minecraft:attribute` protocol ID for `name`.
    #[must_use]
    pub fn attribute_id(&self, name: &str) -> Option<u32> {
        self.attributes.id(name)
    }

    /// Returns the `minecraft:sound_event` protocol ID for `name`.
    #[must_use]
    pub fn sound_event_id(&self, name: &str) -> Option<u32> {
        self.sound_events.id(name)
    }

    /// Returns the `minecraft:menu` protocol ID for `name`.
    #[must_use]
    pub fn menu_id(&self, name: &str) -> Option<u32> {
        self.menus.id(name)
    }

    /// The protocol id of `name` in one of the recipe book registries ([`RECIPE_DISPLAY`], [`SLOT_DISPLAY`] or [`RECIPE_BOOK_CATEGORY`]).
    #[must_use]
    pub fn recipe_book_id(&self, registry: &str, name: &str) -> Option<u32> {
        self.recipe_book
            .iter()
            .find(|(known, _)| *known == registry)
            .and_then(|(_, lookup)| lookup.id(name))
    }

    /// Returns the `minecraft:block_entity_type` protocol ID for `name`.
    #[must_use]
    pub fn block_entity_type_id(&self, name: &str) -> Option<u32> {
        self.block_entity_types.id(name)
    }

    /// Returns the `minecraft:block` protocol ID for `name`.
    #[must_use]
    pub fn block_id(&self, name: &str) -> Option<u32> {
        self.blocks.id(name)
    }

    /// Returns the namespaced item identifier for `id`.
    #[must_use]
    pub fn item_name(&self, id: u32) -> Option<&str> {
        self.items.name(id)
    }

    /// Returns the `minecraft:data_component_type` protocol ID for `name`.
    #[must_use]
    pub fn component_type_id(&self, name: &str) -> Option<u32> {
        self.component_types.id(name)
    }

    /// Returns the namespaced data component type identifier for `id`.
    #[must_use]
    pub fn component_type_name(&self, id: u32) -> Option<&str> {
        self.component_types.name(id)
    }

    /// Returns the `minecraft:potion` protocol ID for `name`.
    #[must_use]
    pub fn potion_id(&self, name: &str) -> Option<u32> {
        self.potions.id(name)
    }

    /// Returns the namespaced potion identifier for `id`.
    #[must_use]
    pub fn potion_name(&self, id: u32) -> Option<&str> {
        self.potions.name(id)
    }

    /// Number of loaded `minecraft:item` entries.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// Number of loaded `minecraft:data_component_type` entries.
    #[must_use]
    pub fn component_type_count(&self) -> usize {
        self.component_types.len()
    }

    /// Number of loaded `minecraft:potion` entries.
    #[must_use]
    pub fn potion_count(&self) -> usize {
        self.potions.len()
    }

    /// Returns the `minecraft:mob_effect` protocol ID for `name`.
    #[must_use]
    pub fn mob_effect_id(&self, name: &str) -> Option<u32> {
        self.mob_effects.id(name)
    }

    /// Returns the namespaced mob effect identifier for `id`.
    #[must_use]
    pub fn mob_effect_name(&self, id: u32) -> Option<&str> {
        self.mob_effects.name(id)
    }

    /// Number of loaded `minecraft:mob_effect` entries.
    #[must_use]
    pub fn mob_effect_count(&self) -> usize {
        self.mob_effects.len()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DynamicLookup {
    entries: Vec<String>,
    name_to_id: BTreeMap<String, u32>,
}

impl DynamicLookup {
    fn from_manifest(manifest: &RegistryManifest, registry: &str) -> Self {
        let Some((_, entries)) = manifest.registries.iter().find(|(key, _)| key == registry) else {
            return Self::default();
        };
        let mut stored = Vec::with_capacity(entries.len());
        let mut name_to_id = BTreeMap::new();
        for (idx, name) in entries.iter().enumerate() {
            let Ok(id) = u32::try_from(idx) else {
                break;
            };
            stored.push(name.clone());
            name_to_id.entry(name.clone()).or_insert(id);
        }
        Self {
            entries: stored,
            name_to_id,
        }
    }

    fn id(&self, name: &str) -> Option<u32> {
        self.name_to_id.get(name).copied()
    }

    fn name(&self, id: u32) -> Option<&str> {
        self.entries.get(id as usize).map(String::as_str)
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Network IDs for data-driven registries synchronized during configuration.
///
/// IDs equal the 0-based entry index in [`RegistryManifest`], matching the
/// order `crate::discovery_java::registry_data` sends in `Registry Data`:
///
/// ```text
/// // crates/rustmc-server/src/discovery_java.rs:77-80
/// for entry in entries {
///     put_string(entry, &mut body);
///     body.push(0); // Entry definition comes from the negotiated core pack.
/// }
/// ```
///
/// and `crate::discovery_java::initial_configuration` (lines 93-95):
///
/// ```text
/// for (registry, entries) in &manifest.registries {
///     packets.push(registry_data(registry, entries));
/// }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DynamicRegistryIds {
    enchantments: DynamicLookup,
    trim_patterns: DynamicLookup,
    trim_materials: DynamicLookup,
    instruments: DynamicLookup,
    damage_types: DynamicLookup,
    chat_types: DynamicLookup,
}

impl DynamicRegistryIds {
    /// Extracts synced network IDs for `minecraft:enchantment`,
    /// `minecraft:trim_pattern`, `minecraft:trim_material`, `minecraft:damage_type`,
    /// `minecraft:chat_type` and `minecraft:instrument` from `manifest`.
    #[must_use]
    pub fn from_manifest(manifest: &RegistryManifest) -> Self {
        Self {
            enchantments: DynamicLookup::from_manifest(manifest, REGISTRY_ENCHANTMENT),
            trim_patterns: DynamicLookup::from_manifest(manifest, REGISTRY_TRIM_PATTERN),
            trim_materials: DynamicLookup::from_manifest(manifest, REGISTRY_TRIM_MATERIAL),
            instruments: DynamicLookup::from_manifest(manifest, REGISTRY_INSTRUMENT),
            damage_types: DynamicLookup::from_manifest(manifest, REGISTRY_DAMAGE_TYPE),
            chat_types: DynamicLookup::from_manifest(manifest, REGISTRY_CHAT_TYPE),
        }
    }

    /// Returns the synced `minecraft:damage_type` network ID for `name`.
    #[must_use]
    pub fn damage_type_id(&self, name: &str) -> Option<u32> {
        self.damage_types.id(name)
    }

    /// Returns the synced `minecraft:chat_type` network ID for `name`.
    #[must_use]
    pub fn chat_type_id(&self, name: &str) -> Option<u32> {
        self.chat_types.id(name)
    }

    /// Returns the synced `minecraft:enchantment` network ID for `name`.
    #[must_use]
    pub fn enchantment_id(&self, name: &str) -> Option<u32> {
        self.enchantments.id(name)
    }

    /// Returns the namespaced `minecraft:enchantment` identifier for `id`.
    #[must_use]
    pub fn enchantment_name(&self, id: u32) -> Option<&str> {
        self.enchantments.name(id)
    }

    /// Returns the synced `minecraft:trim_pattern` network ID for `name`.
    #[must_use]
    pub fn trim_pattern_id(&self, name: &str) -> Option<u32> {
        self.trim_patterns.id(name)
    }

    /// Returns the namespaced `minecraft:trim_pattern` identifier for `id`.
    #[must_use]
    pub fn trim_pattern_name(&self, id: u32) -> Option<&str> {
        self.trim_patterns.name(id)
    }

    /// Returns the synced `minecraft:trim_material` network ID for `name`.
    #[must_use]
    pub fn trim_material_id(&self, name: &str) -> Option<u32> {
        self.trim_materials.id(name)
    }

    /// Returns the namespaced `minecraft:trim_material` identifier for `id`.
    #[must_use]
    pub fn trim_material_name(&self, id: u32) -> Option<&str> {
        self.trim_materials.name(id)
    }

    /// Number of synced `minecraft:enchantment` entries.
    #[must_use]
    pub fn enchantment_count(&self) -> usize {
        self.enchantments.len()
    }

    /// Number of synced `minecraft:trim_pattern` entries.
    #[must_use]
    pub fn trim_pattern_count(&self) -> usize {
        self.trim_patterns.len()
    }

    /// Number of synced `minecraft:trim_material` entries.
    #[must_use]
    pub fn trim_material_count(&self) -> usize {
        self.trim_materials.len()
    }

    /// Returns the synced `minecraft:instrument` network ID for `name`.
    #[must_use]
    pub fn instrument_id(&self, name: &str) -> Option<u32> {
        self.instruments.id(name)
    }

    /// Returns the namespaced `minecraft:instrument` identifier for `id`.
    #[must_use]
    pub fn instrument_name(&self, id: u32) -> Option<&str> {
        self.instruments.name(id)
    }

    /// Number of synced `minecraft:instrument` entries.
    #[must_use]
    pub fn instrument_count(&self) -> usize {
        self.instruments.len()
    }
}

#[cfg(test)]
mod tests;
