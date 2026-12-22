//! What the block entities of a saved chunk show to a client: the pattern of a
//! banner, the creature in a spawner, the food on a campfire.
//!
//! Why: the chunk packet lists these blocks, and without their data a saved
//! world looks bare. The file holds more than a client is told, such as a
//! spawner's waiting list, so only the recorded tags are passed on.
//!
//! Measured on the official Java 26.3 server: a block with each kind of block
//! entity was given data and the chunk and `Block Entity Data` packets a
//! client received were read (docs/provenance/chunk-engine.md). Chests and
//! other containers send nothing.
//!
//! Done: every kind that sends data, except signs (`signs`).
//! TODO: blocks that a player places keep no such data yet (banner patterns,
//! heads of players, pot sherds), and campfires do not cook.
//!
//! Sources: measurements on the official Java 26.3 server.

use std::collections::{BTreeMap, BTreeSet};

use super::nbt::Tag;
use crate::worldgen::blocks::block_entity_type;

/// The tags of the file that every block entity has and no client is sent.
const PLACE: [&str; 6] = ["id", "x", "y", "z", "components", "keepPacked"];
/// Kinds that send everything of their own that the file has.
const WHOLE: [&str; 4] = [
    "structure_block",
    "jigsaw",
    "test_block",
    "test_instance_block",
];

/// The tags each other kind sends.
const SENT: [(&str, &[&str]); 12] = [
    ("banner", &["CustomName", "patterns", "components"]),
    (
        "beacon",
        &["CustomName", "Levels", "primary_effect", "secondary_effect"],
    ),
    ("brushable_block", &["item"]),
    ("campfire", &["Items"]),
    ("conduit", &["Target"]),
    ("decorated_pot", &["item", "sherds"]),
    ("end_gateway", &["Age", "ExactTeleport", "exit_portal"]),
    (
        "mob_spawner",
        &[
            "Delay",
            "MaxNearbyEntities",
            "MaxSpawnDelay",
            "MinSpawnDelay",
            "RequiredPlayerRange",
            "SpawnCount",
            "SpawnData",
            "SpawnRange",
        ],
    ),
    ("shelf", &["Items", "align_items_to_bottom"]),
    ("skull", &["custom_name", "note_block_sound", "profile"]),
    ("trial_spawner", &["spawn_data"]),
    ("vault", &["shared_data"]),
];

/// A block entity of the file, as far as a client is told.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    /// Its block entity type, such as `banner`.
    pub kind: &'static str,
    /// What the client gets; empty when there is nothing to tell.
    pub tag: BTreeMap<String, Tag>,
}

/// The block entities of one chunk that show data, by world position, and
/// the places where such a block has since been replaced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    drawn: BTreeMap<(i32, i32, i32), Drawn>,
    gone: BTreeSet<(i32, i32, i32)>,
}

/// The block entity type of the block `name` if its data is shown.
fn shown_kind(name: &str) -> Option<&'static str> {
    let kind = block_entity_type(name)?;
    (WHOLE.contains(&kind) || SENT.iter().any(|(sent, _)| *sent == kind)).then_some(kind)
}

impl Shown {
    /// Those of `entities` that show data and belong to the block at their
    /// place, which `block_at` names. An entry for another block is a
    /// leftover.
    pub fn read<'a>(
        entities: &[Tag],
        block_at: impl Fn((i32, i32, i32)) -> Option<&'a str>,
    ) -> Self {
        let drawn = entities
            .iter()
            .filter_map(|entity| {
                let number = |name| entity.get(name).and_then(Tag::as_i32);
                let at = (number("x")?, number("y")?, number("z")?);
                let kind = shown_kind(block_at(at)?)?;
                let Tag::Compound(tags) = entity else {
                    return None;
                };
                let id = tags.get("id")?.as_str()?;
                if id.strip_prefix("minecraft:") != Some(kind) {
                    return None;
                }
                let sent = SENT.iter().find(|(sent, _)| *sent == kind);
                let tag = tags
                    .iter()
                    .filter(|(name, _)| match sent {
                        Some((_, names)) => names.contains(&name.as_str()),
                        None => !PLACE.contains(&name.as_str()),
                    })
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect();
                Some((at, Drawn { kind, tag }))
            })
            .collect();
        Self {
            drawn,
            gone: BTreeSet::new(),
        }
    }

    /// What the client is told about the block at `pos`, if anything.
    pub fn tag(&self, pos: (i32, i32, i32)) -> Option<Tag> {
        let drawn = self.drawn.get(&pos)?;
        (!drawn.tag.is_empty()).then(|| Tag::Compound(drawn.tag.clone()))
    }

    /// Forgets what was at `pos`, where another block now stands.
    pub fn forget(&mut self, pos: (i32, i32, i32)) {
        if self.drawn.remove(&pos).is_some() {
            self.gone.insert(pos);
        }
    }

    /// Takes the entries of replaced blocks out of the `block_entities` of a
    /// chunk about to be saved, so that a new banner there stays blank.
    pub fn drop_replaced(&self, stored: &mut BTreeMap<String, Tag>) {
        let Some(Tag::List(entities)) = stored.get_mut("block_entities") else {
            return;
        };
        entities.retain(|entity| {
            let number = |name| entity.get(name).and_then(Tag::as_i32);
            let at = (number("x"), number("y"), number("z"));
            !matches!(at, (Some(x), Some(y), Some(z)) if self.gone.contains(&(x, y, z)))
        });
    }
}

#[cfg(test)]
mod tests;
