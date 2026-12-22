//! Double chests: when a placed chest joins the one next to it, and what is left
//! when one half goes away.
//!
//! Why: players store most of what they own in double chests, and a half that
//! points to nothing is drawn as half a chest.
//! Done: chests, trapped chests and copper chests of every age, by view
//! direction, neighbours, sneaking and the clicked side. All 620 recorded
//! placements come out as on the official server.
//! TODO: copper chests that weather, which have to take their other half along.
//!
//! Sources: placed and broken on the official 26.3 server
//! (docs/provenance/blocks.md).

use std::collections::BTreeMap;

use super::{BlockPos, Face, PlacementRequest, lookup_state, parse_state_key};
use crate::chunk_adapter::RegistryTables;
use crate::vanilla::feature::BlockTags;

const COPPER_CHESTS: &str = "minecraft:copper_chests";
const NAMESPACE: &str = "minecraft:";
const WAXED: &str = "waxed_";
/// The values of `type`.
const SINGLE: &str = "single";
const LEFT: &str = "left";
const RIGHT: &str = "right";
/// What the names of copper chests that have weathered start with, the
/// youngest first.
const AGES: [&str; 3] = ["exposed_", "weathered_", "oxidized_"];

/// Whether `block` is a chest: the plain and trapped one and the official
/// `copper_chests` tag.
pub fn is_chest_block(block: &str, tags: &BlockTags) -> bool {
    matches!(block, "minecraft:chest" | "minecraft:trapped_chest")
        || tags.contains(COPPER_CHESTS, block)
}

/// Whether two chests side by side can be one: they are the same, or both of
/// copper.
fn joins(one: &str, other: &str, tags: &BlockTags) -> bool {
    is_chest_block(one, tags)
        && (one == other
            || (tags.contains(COPPER_CHESTS, one) && tags.contains(COPPER_CHESTS, other)))
}

/// What both halves become when `one` and `other` join: the less weathered of
/// the two, waxed only if both are.
fn joined_name(one: &str, other: &str) -> String {
    if one == other {
        return one.to_owned();
    }
    let parts = |block: &str| {
        let name = block.strip_prefix(NAMESPACE).unwrap_or(block);
        let bare = name.strip_prefix(WAXED);
        let (waxed, name) = (bare.is_some(), bare.unwrap_or(name));
        let age = AGES.into_iter().position(|age| name.starts_with(age));
        (age.map_or(0, |age| age + 1), waxed, name.to_owned())
    };
    let (one, other) = (parts(one), parts(other));
    let waxed = if one.1 && other.1 { WAXED } else { "" };
    let name = if one.0 <= other.0 { one.2 } else { other.2 };
    format!("{NAMESPACE}{waxed}{name}")
}

/// The world and the tables that say what its states are.
pub struct Chests<'a, F> {
    pub tables: &'a RegistryTables,
    pub tags: &'a BlockTags,
    pub block_at: F,
}

/// A chest next to another.
struct Beside<'a> {
    pos: BlockPos,
    block: &'a str,
    props: BTreeMap<&'a str, &'a str>,
}

impl<F: Fn(BlockPos) -> Option<u32>> Chests<'_, F> {
    /// The chest at `pos`, if `block` can join it and its type is `kind`.
    fn joinable(&self, pos: BlockPos, block: &str, kind: &str) -> Option<Beside<'_>> {
        let (other, props) = parse_state_key(self.tables.state_name((self.block_at)(pos)?)?);
        let fits = joins(block, other, self.tags) && props.get("type") == Some(&kind);
        fits.then_some(Beside {
            pos,
            block: other,
            props,
        })
    }

    /// The chest that the half `key` at `pos` points to, if it faces the same
    /// way and has the type `kind`, or else the one that fits.
    fn pointed_to(&self, pos: BlockPos, key: &str, kind: Option<&str>) -> Option<Beside<'_>> {
        let (block, props) = parse_state_key(key);
        let (side, other_kind) = other_half(&props)?;
        self.joinable(side.step(pos), block, kind.unwrap_or(other_kind))
            .filter(|beside| beside.props.get("facing") == props.get("facing"))
    }

    /// The position of the other half of the double chest at `pos`, whose state
    /// is `key`, if it is there and points back.
    pub fn partner(&self, pos: BlockPos, key: &str) -> Option<BlockPos> {
        self.pointed_to(pos, key, None).map(|beside| beside.pos)
    }

    /// Joins a chest that is being placed at `pos` to a single one next to it,
    /// by setting its facing and type. Returns the block it becomes.
    pub(super) fn join_placed(
        &self,
        block: String,
        props: &mut BTreeMap<String, String>,
        request: &PlacementRequest<'_>,
        pos: BlockPos,
    ) -> String {
        let single = |side: Face| {
            let chest = self.joinable(side.step(pos), &block, SINGLE)?;
            let facing = Face::from_name(chest.props.get("facing")?)?;
            Some((side, facing, chest.block))
        };
        let found = if request.sneaking {
            // Only with the chest that was clicked, whichever way it faces.
            single(request.face.opposite())
                .filter(|(side, facing, _)| side.is_horizontal() && side.axis() != facing.axis())
        } else {
            let own = props.get("facing").and_then(|name| Face::from_name(name));
            own.and_then(|own| {
                [own.clockwise(), own.counter_clockwise()]
                    .into_iter()
                    .filter_map(single)
                    .find(|(_, facing, _)| *facing == own)
            })
        };
        let Some((side, facing, other)) = found else {
            return block;
        };
        let kind = if side == facing.clockwise() {
            LEFT
        } else {
            RIGHT
        };
        props.insert("facing".to_owned(), facing.as_str().to_owned());
        props.insert("type".to_owned(), kind.to_owned());
        joined_name(&block, other)
    }

    /// What becomes of the chest next to `pos` now that the block there changed
    /// from the state `old` to `new`: it joins the chest that was placed, or is
    /// single again after its other half is gone.
    pub fn beside_changed(&self, pos: BlockPos, old: &str, new: &str) -> Option<(BlockPos, u32)> {
        let half = |key| other_half(&parse_state_key(key).1);
        let (beside, block, kind) = if let Some((_, kind)) = half(new) {
            let beside = self.pointed_to(pos, new, Some(SINGLE))?;
            (beside, parse_state_key(new).0, kind)
        } else {
            let beside = self.pointed_to(pos, old, None)?;
            let block = beside.block;
            (beside, block, SINGLE)
        };
        let mut props: BTreeMap<String, String> = beside
            .props
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        props.insert("type".to_owned(), kind.to_owned());
        Some((beside.pos, lookup_state(self.tables, block, &props)?))
    }
}

/// Which way the other half is from a half of a double chest, and its `type`.
fn other_half(props: &BTreeMap<&str, &str>) -> Option<(Face, &'static str)> {
    let facing = Face::from_name(props.get("facing")?)?;
    match *props.get("type")? {
        LEFT => Some((facing.clockwise(), RIGHT)),
        RIGHT => Some((facing.counter_clockwise(), LEFT)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
