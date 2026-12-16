//! Block predicates: the questions placement asks about the terrain.
//!
//! Why: "is this air", "is the block below podzol", "would a birch sapling
//! live here" run for nearly every attempt, so each question is compiled to a
//! state set or a flag read.
//! Done: the predicates the Overworld uses. Not done: `unobstructed` always
//! holds, because there are no entities during generation; sturdy faces and
//! solidity use RustMC's block classes instead of exact shapes.
//!
//! Sources: the official 26.3 data files; minecraft.wiki `Block predicate`.

use std::sync::Arc;

use serde_json::Value;

use super::plants::Plants;
use super::provider::{Loader, direction, kind, need};
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::chunk::{MAX_Y, MIN_Y};
use crate::worldgen::{BlockTable, Region, State};

type Offset = (i32, i32, i32);

/// A test of the blocks around a position.
#[derive(Debug)]
pub enum Predicate {
    True,
    /// The state there is in a set: blocks, a tag or fluids.
    In(StateSet, Offset),
    Air(Offset),
    Solid(Offset),
    Replaceable(Offset),
    InsideWorld(Offset),
    SturdyFace(Arc<Plants>, Direction, Offset),
    WouldSurvive(Arc<Plants>, State, Offset),
    /// Every block of the box passes; both corners belong to it.
    Volume {
        min: Offset,
        max: Offset,
        test: Box<Predicate>,
    },
    All(Vec<Predicate>),
    Any(Vec<Predicate>),
    Not(Box<Predicate>),
}

impl Predicate {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        let offset = corner(value.get("offset"))?;
        let list = || -> Result<Vec<Self>, String> {
            need(value, "predicates")?
                .as_array()
                .ok_or("predicates is not a list")?
                .iter()
                .map(|entry| Self::parse(entry, loader))
                .collect()
        };
        Ok(match kind(value).ok_or("predicate without a type")? {
            "true" | "unobstructed" => Self::True,
            "matching_blocks" => Self::In(loader.blocks.holder_set(need(value, "blocks")?), offset),
            "matching_block_tag" => {
                let tag = need(value, "tag")?.as_str().ok_or("tag is not a name")?;
                let tag = tag.trim_start_matches('#');
                if tag == "minecraft:air" {
                    Self::Air(offset)
                } else {
                    Self::In(loader.blocks.tag(tag), offset)
                }
            }
            "matching_fluids" => Self::In(fluids(need(value, "fluids")?, loader)?, offset),
            "solid" => Self::Solid(offset),
            "replaceable" => Self::Replaceable(offset),
            "inside_world_bounds" => Self::InsideWorld(offset),
            "has_sturdy_face" => Self::SturdyFace(
                Arc::clone(&loader.plants),
                direction(
                    need(value, "direction")?
                        .as_str()
                        .ok_or("direction is not a name")?,
                )?,
                offset,
            ),
            "would_survive" => Self::WouldSurvive(
                Arc::clone(&loader.plants),
                loader.blocks.parse(need(value, "state")?)?,
                offset,
            ),
            "volume_match" => Self::Volume {
                min: corner(value.get("min"))?,
                max: corner(value.get("max"))?,
                test: Box::new(Self::parse(need(value, "match")?, loader)?),
            },
            "all_of" => Self::All(list()?),
            "any_of" => Self::Any(list()?),
            "not" => Self::Not(Box::new(Self::parse(need(value, "predicate")?, loader)?)),
            other => return Err(format!("predicate {other}")),
        })
    }

    pub fn test(&self, region: &Region<'_>, x: i32, y: i32, z: i32) -> bool {
        let at = |offset: &Offset| region.get(x + offset.0, y + offset.1, z + offset.2);
        let inside = |offset: &Offset| (MIN_Y..MAX_Y).contains(&(y + offset.1));
        match self {
            Self::True => true,
            Self::In(set, offset) => set.contains(at(offset)) && inside(offset),
            Self::Air(offset) => region.blocks.is_air(at(offset)) && inside(offset),
            Self::Solid(offset) => region.blocks.is_solid(at(offset)),
            Self::Replaceable(offset) => region.blocks.is_replaceable(at(offset)) && inside(offset),
            Self::InsideWorld(offset) => inside(offset),
            Self::SturdyFace(plants, _, offset) => plants.is_sturdy(at(offset)),
            Self::WouldSurvive(plants, state, offset) => {
                plants.survives(region, *state, x + offset.0, y + offset.1, z + offset.2)
            }
            Self::Volume { min, max, test } => (min.0..=max.0).all(|dx| {
                (min.1..=max.1)
                    .all(|dy| (min.2..=max.2).all(|dz| test.test(region, x + dx, y + dy, z + dz)))
            }),
            Self::All(tests) => tests.iter().all(|test| test.test(region, x, y, z)),
            Self::Any(tests) => tests.iter().any(|test| test.test(region, x, y, z)),
            Self::Not(test) => !test.test(region, x, y, z),
        }
    }
}

/// Three whole numbers; zeros when the document writes none.
fn corner(value: Option<&Value>) -> Result<Offset, String> {
    let Some(value) = value else {
        return Ok((0, 0, 0));
    };
    let axis = |index: usize| {
        value
            .get(index)
            .and_then(Value::as_i64)
            .and_then(|number| i32::try_from(number).ok())
            // Features cannot look further than a chunk away.
            .filter(|number| (-16..=16).contains(number))
            .ok_or("offset must be three numbers within 16 blocks")
    };
    Ok((axis(0)?, axis(1)?, axis(2)?))
}

/// The states holding one of the named fluids, `empty` included.
fn fluids(value: &Value, loader: &Loader<'_>) -> Result<StateSet, String> {
    let names: Vec<&str> = match value {
        Value::String(one) => vec![one.as_str()],
        Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let names: Vec<&str> = names
        .into_iter()
        .map(|name| name.strip_prefix("minecraft:").unwrap_or(name))
        .collect();
    if let Some(unknown) = names.iter().find(|name| {
        !matches!(
            **name,
            "empty" | "water" | "flowing_water" | "lava" | "flowing_lava"
        ) && !matches!(**name, "#minecraft:water" | "#minecraft:lava")
    }) {
        return Err(format!("fluid {unknown}"));
    }
    Ok(loader.states(|state| {
        let fluid = fluid_of(loader.blocks, state);
        names.iter().any(|name| match name.strip_prefix('#') {
            Some(tag) => fluid.ends_with(tag.trim_start_matches("minecraft:")),
            None => *name == fluid,
        })
    }))
}

fn fluid_of(blocks: &BlockTable, state: State) -> &'static str {
    let still = || blocks.property(state, "level").unwrap_or("0") == "0";
    match (
        blocks.has_water(state),
        blocks.has_lava(state),
        blocks.is_liquid(state),
    ) {
        (true, _, true) if !still() => "flowing_water",
        (true, ..) => "water",
        (_, true, true) if !still() => "flowing_lava",
        (_, true, _) => "lava",
        _ => "empty",
    }
}
