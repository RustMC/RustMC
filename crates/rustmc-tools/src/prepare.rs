//! Turning the official data generator's output into the files the server
//! reads: the registry manifest and the block-state and biome id table.
//!
//! Why: ids and tags belong to the official game data, which may not be in
//! this repository, so every operator prepares them from their own copy.
//! Done: both files, from the generator's `data` and `reports` folders.
//! Not done: nothing known.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use rustmc_server::chunk_adapter::{RegistryTables, SUPPORTED_PROTOCOL, SUPPORTED_VERSION};
use rustmc_server::preview_data;
use serde_json::{Value, json};

/// Registries whose entries the server sends while a player joins, in the
/// order they are sent.
const REGISTRIES: &[&str] = &[
    "worldgen/biome",
    "chat_type",
    "trim_pattern",
    "trim_material",
    "wolf_variant",
    "wolf_sound_variant",
    "pig_variant",
    "pig_sound_variant",
    "frog_variant",
    "cat_variant",
    "cat_sound_variant",
    "cow_sound_variant",
    "cow_variant",
    "chicken_sound_variant",
    "chicken_variant",
    "zombie_nautilus_variant",
    "painting_variant",
    "sulfur_cube_archetype",
    "dimension_type",
    "damage_type",
    "banner_pattern",
    "enchantment",
    "jukebox_song",
    "instrument",
    "test_environment",
    "test_instance",
    "dialog",
    "world_clock",
    "timeline",
    "decorated_pot_pattern",
    "block_transformer",
    "worldgen/block_state_provider",
];

fn read_json(path: &Path) -> Result<Value, Box<dyn Error>> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn files_under(root: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            result.extend(files_under(&path)?);
        } else if path.extension().is_some_and(|ext| ext == "json") {
            result.push(path);
        }
    }
    result.sort();
    Ok(result)
}

fn names(root: &Path, registry: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let prefix = root.join("data/minecraft").join(registry);
    files_under(&prefix)?
        .into_iter()
        .map(|path| {
            let relative = path.strip_prefix(&prefix)?;
            Ok(format!(
                "minecraft:{}",
                relative.with_extension("").to_string_lossy()
            ))
        })
        .collect()
}

fn resolve_tag(
    tag: &str,
    definitions: &BTreeMap<String, Value>,
    ids: &BTreeMap<String, usize>,
    trail: &mut BTreeSet<String>,
) -> Result<BTreeSet<usize>, Box<dyn Error>> {
    if !trail.insert(tag.to_string()) {
        return Err(format!("cyclic registry tag {tag}").into());
    }
    let values = definitions[tag]["values"]
        .as_array()
        .ok_or_else(|| format!("tag {tag} has no values array"))?;
    let mut result = BTreeSet::new();
    for raw in values {
        let (value, required) = if let Some(text) = raw.as_str() {
            (text, true)
        } else {
            (
                raw["id"].as_str().ok_or("tag value without id")?,
                raw["required"].as_bool().unwrap_or(true),
            )
        };
        if let Some(nested) = value.strip_prefix('#') {
            if definitions.contains_key(nested) {
                result.extend(resolve_tag(nested, definitions, ids, trail)?);
            } else if required {
                return Err(format!("missing tag {nested}").into());
            }
        } else if let Some(id) = ids.get(value) {
            result.insert(*id);
        } else if required {
            return Err(format!("missing entry {value}").into());
        }
    }
    trail.remove(tag);
    Ok(result)
}

/// The registry manifest, as TOML. `data_root` holds `data/minecraft`.
pub fn registry_manifest(
    data_root: &Path,
    registries_report: &Path,
) -> Result<String, Box<dyn Error>> {
    let static_report: Value = read_json(registries_report)?;
    let mut registry_keys: BTreeSet<String> = REGISTRIES.iter().map(|s| (*s).to_string()).collect();
    let static_object = static_report.as_object().ok_or("invalid registry report")?;
    registry_keys.extend(
        static_object
            .keys()
            .filter_map(|k| k.strip_prefix("minecraft:").map(str::to_string)),
    );
    let mut tags: BTreeMap<String, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    for registry in registry_keys {
        let prefix = data_root.join("data/minecraft/tags").join(&registry);
        let definitions: BTreeMap<String, Value> = files_under(&prefix)?
            .into_iter()
            .map(|path| -> Result<_, Box<dyn Error>> {
                let relative = path.strip_prefix(&prefix)?;
                Ok((
                    format!(
                        "minecraft:{}",
                        relative.with_extension("").to_string_lossy()
                    ),
                    read_json(&path)?,
                ))
            })
            .collect::<Result<_, _>>()?;
        if definitions.is_empty() {
            continue;
        }
        let entries = if REGISTRIES.contains(&registry.as_str()) {
            names(data_root, &registry)?
        } else {
            let values = static_report[format!("minecraft:{registry}")]["entries"]
                .as_object()
                .ok_or("missing static registry entries")?;
            let mut entries: Vec<_> = values
                .iter()
                .map(|(name, value)| {
                    (
                        name.clone(),
                        value["protocol_id"].as_u64().unwrap_or(u64::MAX),
                    )
                })
                .collect();
            entries.sort_by_key(|(_, id)| *id);
            if entries
                .iter()
                .enumerate()
                .any(|(i, (_, id))| *id != i as u64)
            {
                return Err(format!("noncontiguous static registry IDs in {registry}").into());
            }
            entries.into_iter().map(|(name, _)| name).collect()
        };
        let ids: BTreeMap<_, _> = entries
            .into_iter()
            .enumerate()
            .map(|(i, name)| (name, i))
            .collect();
        let mut resolved = BTreeMap::new();
        for tag in definitions.keys() {
            resolved.insert(
                tag.clone(),
                resolve_tag(tag, &definitions, &ids, &mut BTreeSet::new())?
                    .into_iter()
                    .collect(),
            );
        }
        tags.insert(registry, resolved);
    }
    let mut lines = vec!["version = \"26.3\"".to_string(), "[registries]".to_string()];
    for registry in REGISTRIES {
        let entries = names(data_root, registry)?;
        if entries.is_empty()
            && ![
                "dialog",
                "test_environment",
                "test_instance",
                "worldgen/block_state_provider",
            ]
            .contains(registry)
        {
            return Err(format!("expected entries for {registry}").into());
        }
        lines.push(format!(
            "{} = [",
            serde_json::to_string(&format!("minecraft:{registry}"))?
        ));
        for name in &entries {
            lines.push(format!("  {},", serde_json::to_string(name)?));
        }
        lines.push("]".to_string());
    }
    lines.push("[static_registry_sizes]".to_string());
    for registry in tags
        .keys()
        .filter(|name| !REGISTRIES.contains(&name.as_str()))
    {
        let size = static_report[format!("minecraft:{registry}")]["entries"]
            .as_object()
            .ok_or("missing static registry")?
            .len();
        lines.push(format!(
            "{} = {size}",
            serde_json::to_string(&format!("minecraft:{registry}"))?
        ));
    }
    for (registry, values) in tags {
        lines.push(format!(
            "[tags.{}]",
            serde_json::to_string(&format!("minecraft:{registry}"))?
        ));
        for (tag, ids) in values {
            lines.push(format!(
                "{} = {}",
                serde_json::to_string(&tag)?,
                serde_json::to_string(&ids)?
            ));
        }
    }
    Ok(lines.join("\n") + "\n")
}

fn state_table(report: &Value) -> Result<(BTreeMap<String, u32>, u32), String> {
    let blocks = report
        .as_object()
        .ok_or("blocks report must be a JSON object")?;
    let mut states = BTreeMap::new();
    let mut largest = None::<u32>;
    for (block, data) in blocks {
        let entries = data
            .get("states")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{block} has no states array"))?;
        if entries.is_empty() {
            return Err(format!("{block} has no states"));
        }
        let mut default_count = 0;
        for entry in entries {
            let id = u32::try_from(
                entry
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| format!("{block} has a state without an id"))?,
            )
            .map_err(|_| format!("{block} has an out-of-range state id"))?;
            largest = Some(largest.map_or(id, |value| value.max(id)));
            let properties = entry.get("properties").and_then(Value::as_object);
            let key = match properties {
                Some(properties) if !properties.is_empty() => {
                    let parts = properties
                        .iter()
                        .map(|(name, value)| {
                            value
                                .as_str()
                                .map(|value| format!("{name}={value}"))
                                .ok_or_else(|| format!("{block} has a non-string property"))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    format!("{block}[{}]", parts.join(","))
                }
                _ => block.clone(),
            };
            if states.insert(key.clone(), id).is_some() {
                return Err(format!("duplicate state {key}"));
            }
            if entry.get("default").and_then(Value::as_bool) == Some(true) {
                default_count += 1;
                // The material rules emit bare block names. This alias
                // resolves each one to the report's explicit default state.
                states.insert(block.clone(), id);
            }
        }
        if default_count != 1 {
            return Err(format!("{block} must have exactly one default state"));
        }
    }
    let count = largest
        .and_then(|id| id.checked_add(1))
        .ok_or("blocks report has no valid state count")?;
    Ok((states, count))
}

/// The block-state and biome id table, as JSON, from `reports/blocks.json`
/// and a manifest written by [`registry_manifest`].
pub fn chunk_table(blocks_report: &Path, manifest: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    let (states, state_count) = state_table(&read_json(blocks_report)?)?;
    let manifest = preview_data::load(manifest)?;
    let biomes = manifest
        .registries
        .iter()
        .find(|(name, _)| name == "minecraft:worldgen/biome")
        .ok_or("preview manifest has no biome registry")?
        .1
        .iter()
        .enumerate()
        .map(|(id, name)| (name.clone(), id as u32))
        .collect::<BTreeMap<_, _>>();
    let document = json!({
        "version": SUPPORTED_VERSION,
        "protocol": SUPPORTED_PROTOCOL,
        "block_state_count": state_count,
        "biome_count": biomes.len(),
        "block_states": states,
        "biomes": biomes,
    });
    let encoded = serde_json::to_vec(&document)?;
    RegistryTables::from_provisioned(std::str::from_utf8(&encoded)?)?;
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_alias_and_sorted_properties_preserve_report_ids() {
        let report = json!({
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:oak_log": {"states": [
                {"id": 4, "properties": {"axis": "x"}},
                {"id": 5, "properties": {"axis": "y"}, "default": true}
            ]}
        });
        let (states, count) = state_table(&report).unwrap();
        assert_eq!(count, 6);
        assert_eq!(states["minecraft:oak_log"], 5);
        assert_eq!(states["minecraft:oak_log[axis=x]"], 4);
        assert_eq!(states["minecraft:oak_log[axis=y]"], 5);
    }

    #[test]
    fn missing_or_ambiguous_default_is_rejected() {
        for report in [
            json!({"minecraft:air": {"states": [{"id": 0}]}}),
            json!({"minecraft:air": {"states": [
                {"id": 0, "default": true}, {"id": 1, "default": true}
            ]}}),
        ] {
            assert!(state_table(&report).is_err());
        }
    }
}
