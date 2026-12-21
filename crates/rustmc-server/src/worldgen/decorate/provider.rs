//! Number and block-state providers, read from data once and sampled fast.
//!
//! Why: nearly every feature asks for "a height between two and four" or "one
//! of these flowers". The data's JSON is compiled to small enums over block
//! state ids here, so sampling never looks at a string.
//! Done: the int, float and state providers the Overworld uses, references
//! into the `block_state_provider` registry, and the [`Loader`] every parser
//! shares. Not done: nothing known.
//!
//! Sources: the official 26.3 data files; minecraft.wiki `Configured
//! feature/int provider`, `Block state provider`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use super::feature::Feature;
use super::plants::Plants;
pub use super::predicate::Predicate;
use crate::vanilla::noise::{NoiseParameters, NoiseStack, NormalNoise};
use crate::vanilla::random::{DecorationRandom, LegacyRandom};
use crate::vanilla::worldgen::read_json;
use crate::world::Direction;
use crate::worldgen::blocks::StateSet;
use crate::worldgen::{BlockTable, Region, State};

/// How deep providers and features may refer to each other.
pub const MAX_DEPTH: usize = 16;

/// What the parsers need: the block registry and the data root. Documents
/// named by id are read once.
pub struct Loader<'a> {
    pub blocks: &'a BlockTable,
    /// The directory that contains `data/minecraft`.
    pub data: PathBuf,
    pub plants: Arc<Plants>,
    documents: RefCell<HashMap<String, Arc<Value>>>,
    /// Configured features by id, so that every user shares one copy.
    pub(super) features: RefCell<HashMap<String, Arc<Feature>>>,
    /// How deep feature parsing currently is.
    pub(super) depth: Cell<usize>,
    /// Feature ids or kinds that will draw nothing, and why.
    pub(super) unsupported: RefCell<BTreeMap<String, String>>,
}

impl<'a> Loader<'a> {
    pub fn new(blocks: &'a BlockTable, data: impl Into<PathBuf>) -> Self {
        Self {
            blocks,
            data: data.into(),
            plants: Arc::new(Plants::new(blocks)),
            documents: RefCell::default(),
            features: RefCell::default(),
            depth: Cell::new(0),
            unsupported: RefCell::default(),
        }
    }

    /// The document `id` of a `worldgen` registry, such as `feature`.
    pub fn document(&self, registry: &str, id: &str) -> Result<Arc<Value>, String> {
        let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
        let key = format!("{registry}/{namespace}:{path}");
        if let Some(found) = self.documents.borrow().get(&key) {
            return Ok(Arc::clone(found));
        }
        let file = self
            .data
            .join("data")
            .join(namespace)
            .join("worldgen")
            .join(registry)
            .join(format!("{path}.json"));
        let document = Arc::new(read_json(&file).map_err(|error| error.to_string())?);
        self.documents
            .borrow_mut()
            .insert(key, Arc::clone(&document));
        Ok(document)
    }

    /// The Overworld's sea level: water fills up to the block below it.
    pub fn sea_level(&self) -> Result<i32, String> {
        int(
            &*self.document("noise_settings", "minecraft:overworld")?,
            "sea_level",
        )
    }

    /// Supplies a document without a file, for tests and built-in data.
    pub fn insert(&self, registry: &str, id: &str, document: Value) {
        self.documents
            .borrow_mut()
            .insert(format!("{registry}/{id}"), Arc::new(document));
    }

    /// A set holding the states the closure accepts.
    pub fn states(&self, mut member: impl FnMut(State) -> bool) -> StateSet {
        let mut set = self.blocks.states_of(&[]);
        for state in 0..self.blocks.len() as State {
            if member(state) {
                set.insert(state);
            }
        }
        set
    }
}

/// The type name of a document without its namespace.
pub fn kind(value: &Value) -> Option<&str> {
    let name = value.get("type")?.as_str()?;
    Some(name.strip_prefix("minecraft:").unwrap_or(name))
}

/// A member that must be there.
pub fn need<'v>(value: &'v Value, key: &str) -> Result<&'v Value, String> {
    value.get(key).ok_or_else(|| format!("missing {key}"))
}

pub fn int(value: &Value, key: &str) -> Result<i32, String> {
    need(value, key)?
        .as_i64()
        .and_then(|number| i32::try_from(number).ok())
        .ok_or_else(|| format!("{key} is not an integer"))
}

pub fn int_or(value: &Value, key: &str, default: i32) -> Result<i32, String> {
    match value.get(key) {
        None => Ok(default),
        Some(_) => int(value, key),
    }
}

pub fn float_or(value: &Value, key: &str, default: f32) -> Result<f32, String> {
    match value.get(key) {
        None => Ok(default),
        Some(number) => number
            .as_f64()
            .map(|number| number as f32)
            .ok_or_else(|| format!("{key} is not a number")),
    }
}

pub fn direction(name: &str) -> Result<Direction, String> {
    Ok(match name {
        "down" => Direction::Down,
        "up" => Direction::Up,
        "north" => Direction::North,
        "south" => Direction::South,
        "west" => Direction::West,
        "east" => Direction::East,
        other => return Err(format!("unknown direction {other}")),
    })
}

pub fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Down => "down",
        Direction::Up => "up",
        Direction::North => "north",
        Direction::South => "south",
        Direction::West => "west",
        Direction::East => "east",
    }
}

/// Picks an entry of a weighted list, given its total weight, with one draw.
pub fn pick<'e, T>(
    entries: &'e [(T, i32)],
    total: i32,
    random: &mut DecorationRandom,
) -> Option<&'e T> {
    if total <= 0 {
        return None;
    }
    let mut left = random.next_int_bounded(total);
    for (entry, weight) in entries {
        left -= weight;
        if left < 0 {
            return Some(entry);
        }
    }
    None
}

/// The entries and total weight of a weighted list in data.
pub fn weighted<T>(
    value: &Value,
    key: &str,
    mut parse: impl FnMut(&Value) -> Result<T, String>,
) -> Result<(Vec<(T, i32)>, i32), String> {
    let mut entries = Vec::new();
    let mut total = 0i32;
    for entry in need(value, key)?.as_array().ok_or("not a weighted list")? {
        let weight = int_or(entry, "weight", 1)?;
        if weight <= 0 {
            return Err("weights must be positive".to_owned());
        }
        total = total.checked_add(weight).ok_or("weights overflow")?;
        entries.push((parse(need(entry, "data")?)?, weight));
    }
    if entries.is_empty() {
        return Err("empty weighted list".to_owned());
    }
    Ok((entries, total))
}

/// A source of whole numbers.
#[derive(Debug, Clone)]
pub enum IntProvider {
    Constant(i32),
    Uniform(i32, i32),
    BiasedToBottom(i32, i32),
    VeryBiasedToBottom {
        min: i32,
        max: i32,
        inner: i32,
    },
    Clamped {
        min: i32,
        max: i32,
        source: Box<IntProvider>,
    },
    ClampedNormal {
        mean: f32,
        deviation: f32,
        min: i32,
        max: i32,
    },
    Weighted {
        entries: Vec<(IntProvider, i32)>,
        total: i32,
    },
    Trapezoid {
        min: i32,
        max: i32,
        plateau: i32,
    },
    /// A height range's trapezoid: the same odds, other draws.
    HeightTrapezoid {
        min: i32,
        max: i32,
        plateau: i32,
    },
}

impl IntProvider {
    pub fn parse(value: &Value) -> Result<Self, String> {
        if let Some(number) = value.as_i64() {
            return i32::try_from(number)
                .map(Self::Constant)
                .map_err(|_| "integer out of range".to_owned());
        }
        let bound = |long: &str, short: &str| {
            int(value, long)
                .or_else(|_| int(value, short))
                .map_err(|_| format!("missing {long}"))
        };
        let bounds = || {
            let (min, max) = (
                bound("min_inclusive", "min")?,
                bound("max_inclusive", "max")?,
            );
            if max < min {
                return Err(format!("range {min}..={max} is empty"));
            }
            Ok((min, max))
        };
        Ok(match kind(value).ok_or("number provider without a type")? {
            "constant" => Self::Constant(int(value, "value")?),
            "uniform" => {
                let (min, max) = bounds()?;
                Self::Uniform(min, max)
            }
            "biased_to_bottom" => {
                let (min, max) = bounds()?;
                Self::BiasedToBottom(min, max)
            }
            "very_biased_to_bottom" => {
                let (min, max) = bounds()?;
                Self::VeryBiasedToBottom {
                    min,
                    max,
                    inner: int_or(value, "inner", 1)?,
                }
            }
            "clamped" => {
                let (min, max) = bounds()?;
                Self::Clamped {
                    min,
                    max,
                    source: Box::new(Self::parse(need(value, "source")?)?),
                }
            }
            "clamped_normal" => {
                let (min, max) = bounds()?;
                Self::ClampedNormal {
                    mean: float_or(value, "mean", 0.0)?,
                    deviation: float_or(value, "deviation", 1.0)?,
                    min,
                    max,
                }
            }
            "weighted_list" => {
                let (entries, total) = weighted(value, "distribution", Self::parse)?;
                Self::Weighted { entries, total }
            }
            "trapezoid" => {
                let (min, max) = bounds()?;
                Self::Trapezoid {
                    min,
                    max,
                    plateau: int_or(value, "plateau", 0)?,
                }
            }
            other => return Err(format!("int provider {other}")),
        })
    }

    /// The lowest and highest value the provider can give.
    pub fn bounds(&self) -> (i32, i32) {
        match self {
            Self::Constant(value) => (*value, *value),
            Self::Uniform(min, max) | Self::BiasedToBottom(min, max) => (*min, *max),
            Self::VeryBiasedToBottom { min, max, .. }
            | Self::ClampedNormal { min, max, .. }
            | Self::Trapezoid { min, max, .. }
            | Self::HeightTrapezoid { min, max, .. } => (*min, *max),
            Self::Clamped { min, max, source } => {
                let (low, high) = source.bounds();
                (low.clamp(*min, *max), high.clamp(*min, *max))
            }
            Self::Weighted { entries, .. } => entries
                .iter()
                .map(|(entry, _)| entry.bounds())
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                .unwrap_or((0, 0)),
        }
    }

    /// Draws a value. A constant costs no draw and a uniform exactly one.
    pub fn sample(&self, random: &mut DecorationRandom) -> i32 {
        match self {
            Self::Constant(value) => *value,
            Self::Uniform(min, max) => between(random, *min, *max),
            Self::BiasedToBottom(min, max) => {
                let bound = random.next_int_bounded(max - min + 1) + 1;
                min + random.next_int_bounded(bound)
            }
            Self::VeryBiasedToBottom { min, max, inner } => {
                very_biased_to_bottom(random, *min, *max, *inner)
            }
            Self::Clamped { min, max, source } => source.sample(random).clamp(*min, *max),
            Self::ClampedNormal {
                mean,
                deviation,
                min,
                max,
            } => {
                let value = mean + random.next_gaussian() as f32 * deviation;
                value.clamp(*min as f32, *max as f32) as i32
            }
            Self::Weighted { entries, total } => {
                pick(entries, *total, random).map_or(0, |entry| entry.sample(random))
            }
            Self::Trapezoid { min, max, plateau } => trapezoid(random, *min, *max, *plateau),
            Self::HeightTrapezoid { min, max, plateau } => {
                height_trapezoid(random, *min, *max, *plateau)
            }
        }
    }
}

/// Uniform over both ends; always one draw.
pub fn between(random: &mut DecorationRandom, min: i32, max: i32) -> i32 {
    min + random.next_int_bounded((max - min).max(0) + 1)
}

/// A difference of two uniform draws, high minus low: a triangle around the
/// middle, or with a plateau a trapezoid. Two draws, even for a single value.
fn trapezoid(random: &mut DecorationRandom, min: i32, max: i32, plateau: i32) -> i32 {
    let (low, high) = slopes(min, max, plateau);
    min + low + random.next_int_bounded(high + 1) - random.next_int_bounded(low + 1)
}

/// The trapezoid of a height range, which adds its draws instead.
fn height_trapezoid(random: &mut DecorationRandom, min: i32, max: i32, plateau: i32) -> i32 {
    let (low, high) = slopes(min, max, plateau);
    if low <= 0 {
        return between(random, min, max);
    }
    min + random.next_int_bounded(high + 1) + random.next_int_bounded(low + 1)
}

/// The spans of the two draws whose sum covers `min..=max`.
fn slopes(min: i32, max: i32, plateau: i32) -> (i32, i32) {
    let span = (max - min).max(0);
    let low = (span - plateau).max(0) / 2;
    (low, span - low)
}

/// Three nested draws, each below the one before.
pub fn very_biased_to_bottom(random: &mut DecorationRandom, min: i32, max: i32, inner: i32) -> i32 {
    if max - min - inner < 0 {
        return min;
    }
    let mut up_to = |low: i32, high: i32| {
        if low >= high {
            low
        } else {
            between(random, low, high)
        }
    };
    let first = up_to(min + inner, max);
    let second = up_to(min, first - 1);
    up_to(min, second - 1 + inner)
}

/// A source of fractions.
#[derive(Debug, Clone)]
pub enum FloatProvider {
    Constant(f32),
    Uniform(f32, f32),
    ClampedNormal {
        mean: f32,
        deviation: f32,
        min: f32,
        max: f32,
    },
    Trapezoid {
        min: f32,
        max: f32,
        plateau: f32,
    },
}

impl FloatProvider {
    pub fn parse(value: &Value) -> Result<Self, String> {
        if let Some(number) = value.as_f64() {
            return Ok(Self::Constant(number as f32));
        }
        Ok(match kind(value).ok_or("float provider without a type")? {
            "constant" => Self::Constant(float_or(value, "value", 0.0)?),
            "uniform" => Self::Uniform(
                float_or(value, "min_inclusive", 0.0)?,
                float_or(value, "max_exclusive", 1.0)?,
            ),
            "clamped_normal" => Self::ClampedNormal {
                mean: float_or(value, "mean", 0.0)?,
                deviation: float_or(value, "deviation", 1.0)?,
                min: float_or(value, "min", 0.0)?,
                max: float_or(value, "max", 1.0)?,
            },
            "trapezoid" => Self::Trapezoid {
                min: float_or(value, "min", 0.0)?,
                max: float_or(value, "max", 1.0)?,
                plateau: float_or(value, "plateau", 0.0)?,
            },
            other => return Err(format!("float provider {other}")),
        })
    }

    pub fn sample(&self, random: &mut DecorationRandom) -> f32 {
        match self {
            Self::Constant(value) => *value,
            Self::Uniform(min, max) => min + random.next_float() * (max - min),
            Self::ClampedNormal {
                mean,
                deviation,
                min,
                max,
            } => (mean + random.next_gaussian() as f32 * deviation)
                .max(*min)
                .min(*max),
            Self::Trapezoid { min, max, plateau } => {
                let span = max - min;
                let low = (span - plateau) / 2.0;
                min + random.next_float() * (span - low) + random.next_float() * low
            }
        }
    }
}

/// A noise of a state provider with the scale positions are read at.
pub struct ProviderNoise {
    stack: NoiseStack,
    scale: f64,
}

impl std::fmt::Debug for ProviderNoise {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ProviderNoise(scale {})", self.scale)
    }
}

impl ProviderNoise {
    fn parse(value: &Value, noise: &str, scale: &str) -> Result<Self, String> {
        let shape = need(value, noise)?;
        let mut parameters = NoiseParameters::new(int(shape, "base_octave")?);
        if let Some(amplitude) = shape.get("base_amplitude").and_then(Value::as_f64) {
            parameters.base_amplitude = amplitude;
        }
        if let Some(count) = shape.get("octave_count").and_then(Value::as_u64) {
            parameters.octave_count = usize::try_from(count.clamp(1, 32)).unwrap_or(1);
        }
        let seed = need(value, "seed")?
            .as_i64()
            .ok_or("seed is not a number")?;
        Ok(Self {
            stack: NormalNoise::new(&parameters).create_legacy(&mut LegacyRandom::new(seed)),
            scale: f64::from(float_or(value, scale, 1.0)?),
        })
    }

    fn get(&self, x: i32, y: i32, z: i32) -> f64 {
        f64::from(self.stack.get(
            f64::from(x) * self.scale,
            f64::from(y) * self.scale,
            f64::from(z) * self.scale,
        ))
    }

    /// The entry of a list at the noise value, the ends at -1 and 1.
    fn choose(&self, count: usize, x: i32, y: i32, z: i32) -> usize {
        let at = ((1.0 + self.get(x, y, z)) / 2.0).clamp(0.0, 0.9999);
        (at * count as f64) as usize
    }
}

/// A source of block states.
#[derive(Debug)]
pub enum StateProvider {
    State(State),
    Weighted {
        entries: Vec<(State, i32)>,
        total: i32,
    },
    /// Turns `axis` or `facing`, at random unless a direction is fixed.
    Rotated {
        source: Box<StateProvider>,
        direction: Option<Direction>,
    },
    /// Overrides a number property; `names` are the values from `first` up.
    RandomizedInt {
        source: Box<StateProvider>,
        property: String,
        values: IntProvider,
        first: i32,
        names: Vec<String>,
    },
    /// The first rule whose predicate holds answers, else the fallback.
    RuleBased {
        rules: Vec<(Predicate, StateProvider)>,
        fallback: Option<Box<StateProvider>>,
    },
    /// Any of the blocks, all as likely.
    RandomBlock(Vec<State>),
    Noise {
        noise: Box<ProviderNoise>,
        states: Vec<State>,
    },
    DualNoise {
        noise: Box<ProviderNoise>,
        slow: Box<ProviderNoise>,
        states: Vec<State>,
        /// Fewest and most different states at one place.
        variety: (i32, i32),
    },
    NoiseThreshold {
        noise: Box<ProviderNoise>,
        threshold: f32,
        high_chance: f32,
        default: State,
        low: Vec<State>,
        high: Vec<State>,
    },
}

/// How far apart the slow noise is read for each state of a mix.
const VARIETY_STEP: (i32, i32) = (54_545, 34_234);

impl StateProvider {
    pub fn parse(value: &Value, loader: &Loader<'_>) -> Result<Self, String> {
        Self::parse_at(value, loader, 0)
    }

    fn parse_at(value: &Value, loader: &Loader<'_>, depth: usize) -> Result<Self, String> {
        if depth > MAX_DEPTH {
            return Err("state providers refer to each other".to_owned());
        }
        let blocks = loader.blocks;
        if let Some(name) = value.as_str() {
            // A name is a block, or else a provider of the registry.
            return match blocks.parse(value) {
                Ok(state) => Ok(Self::State(state)),
                Err(unknown) => {
                    let document = loader
                        .document("block_state_provider", name)
                        .map_err(|_| unknown)?;
                    Self::parse_at(&document, loader, depth + 1)
                }
            };
        }
        let Some(kind) = kind(value) else {
            return blocks.parse(value).map(Self::State);
        };
        let nested = |key: &str| Self::parse_at(need(value, key)?, loader, depth + 1);
        let states = |key: &str| -> Result<Vec<State>, String> {
            let list: Vec<State> = need(value, key)?
                .as_array()
                .ok_or_else(|| format!("{key} is not a list"))?
                .iter()
                .map(|state| blocks.parse(state))
                .collect::<Result<_, _>>()?;
            if list.is_empty() {
                return Err(format!("{key} is empty"));
            }
            Ok(list)
        };
        let noise = |noise: &str, scale: &str| ProviderNoise::parse(value, noise, scale);
        Ok(match kind {
            "simple" | "simple_state_provider" => Self::State(blocks.parse(need(value, "state")?)?),
            "weighted" | "weighted_state_provider" => {
                let (entries, total) = weighted(value, "entries", |data| blocks.parse(data))?;
                Self::Weighted { entries, total }
            }
            "rotated" | "rotated_block_provider" => Self::Rotated {
                source: Box::new(nested("state")?),
                direction: match value.get("direction").and_then(Value::as_str) {
                    Some(name) => Some(direction(name)?),
                    None => None,
                },
            },
            "randomized_int" | "randomized_int_state_provider" => {
                let values = IntProvider::parse(need(value, "values")?)?;
                let (first, last) = values.bounds();
                // No block property has more values than this.
                if last - first > 256 {
                    return Err("too many property values".to_owned());
                }
                Self::RandomizedInt {
                    source: Box::new(nested("source")?),
                    property: need(value, "property")?
                        .as_str()
                        .ok_or("property is not a name")?
                        .to_owned(),
                    values,
                    first,
                    names: (first..=last).map(|number| number.to_string()).collect(),
                }
            }
            "rule_based" | "rule_based_state_provider" => {
                let mut rules = Vec::new();
                for rule in need(value, "rules")?.as_array().ok_or("rules is no list")? {
                    rules.push((
                        Predicate::parse(need(rule, "if_true")?, loader)?,
                        Self::parse_at(need(rule, "then")?, loader, depth + 1)?,
                    ));
                }
                Self::RuleBased {
                    rules,
                    fallback: match value.get("fallback") {
                        Some(_) => Some(Box::new(nested("fallback")?)),
                        None => None,
                    },
                }
            }
            "random_block" => {
                let list = blocks_in_order(need(value, "blocks")?, blocks);
                if list.is_empty() {
                    return Err("random_block without blocks".to_owned());
                }
                Self::RandomBlock(list)
            }
            "noise" | "noise_provider" => Self::Noise {
                noise: Box::new(noise("noise", "scale")?),
                states: states("states")?,
            },
            "dual_noise" | "dual_noise_provider" => {
                let range = need(value, "variety")?;
                let end = |index: usize| {
                    range
                        .get(index)
                        .and_then(Value::as_i64)
                        .and_then(|number| i32::try_from(number).ok())
                        .filter(|number| (1..=64).contains(number))
                        .ok_or("bad variety")
                };
                Self::DualNoise {
                    noise: Box::new(noise("noise", "scale")?),
                    slow: Box::new(noise("slow_noise", "slow_scale")?),
                    states: states("states")?,
                    variety: (end(0)?, end(1)?),
                }
            }
            "noise_threshold" | "noise_threshold_provider" => Self::NoiseThreshold {
                noise: Box::new(noise("noise", "scale")?),
                threshold: float_or(value, "threshold", 0.0)?,
                high_chance: float_or(value, "high_chance", 0.0)?,
                default: blocks.parse(need(value, "default_state")?)?,
                low: states("low_states")?,
                high: states("high_states")?,
            },
            other => return Err(format!("state provider {other}")),
        })
    }

    /// The state to place at a position, or none when no rule applies.
    pub fn sample(
        &self,
        region: &Region<'_>,
        random: &mut DecorationRandom,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<State> {
        let blocks = region.blocks;
        match self {
            Self::State(state) => Some(*state),
            Self::Weighted { entries, total } => pick(entries, *total, random).copied(),
            Self::Rotated { source, direction } => {
                let state = source.sample(region, random, x, y, z)?;
                Some(rotate(blocks, state, *direction, random))
            }
            Self::RandomizedInt {
                source,
                property,
                values,
                first,
                names,
            } => {
                let state = source.sample(region, random, x, y, z)?;
                let name = names.get((values.sample(random) - first) as usize)?;
                Some(blocks.with(state, property, name))
            }
            Self::RuleBased { rules, fallback } => rules
                .iter()
                .find(|(predicate, _)| predicate.test(region, x, y, z))
                .map(|(_, then)| then)
                .or(fallback.as_deref())?
                .sample(region, random, x, y, z),
            Self::RandomBlock(states) => any(states, random),
            Self::Noise { noise, states } => {
                states.get(noise.choose(states.len(), x, y, z)).copied()
            }
            Self::DualNoise {
                noise,
                slow,
                states,
                variety,
            } => {
                // The slow noise says how many states mix here and which.
                let at = ((slow.get(x, y, z) + 1.0) / 2.0).clamp(0.0, 1.0);
                let (few, many) = (f64::from(variety.0), f64::from(variety.1 + 1));
                let count = ((few + at * (many - few)) as i32).clamp(variety.0, variety.1);
                let nth = noise.choose(count as usize, x, y, z) as i32;
                let (x, z) = (
                    x.wrapping_add(nth.wrapping_mul(VARIETY_STEP.0)),
                    z.wrapping_add(nth.wrapping_mul(VARIETY_STEP.1)),
                );
                states.get(slow.choose(states.len(), x, y, z)).copied()
            }
            Self::NoiseThreshold {
                noise,
                threshold,
                high_chance,
                default,
                low,
                high,
            } => {
                if noise.get(x, y, z) < f64::from(*threshold) {
                    any(low, random)
                } else if random.next_float() < *high_chance {
                    any(high, random)
                } else {
                    Some(*default)
                }
            }
        }
    }
}

/// One of the states, all as likely.
fn any(states: &[State], random: &mut DecorationRandom) -> Option<State> {
    let count = i32::try_from(states.len())
        .ok()
        .filter(|count| *count > 0)?;
    states.get(random.next_int_bounded(count) as usize).copied()
}

/// The default states of a block, `#tag` or list, in the data's order.
pub fn blocks_in_order(value: &Value, blocks: &BlockTable) -> Vec<State> {
    let names: Vec<&str> = match value {
        Value::String(one) => match one.strip_prefix('#') {
            Some(tag) => blocks
                .tags()
                .members(tag)
                .unwrap_or_default()
                .iter()
                .map(String::as_str)
                .collect(),
            None => vec![one.as_str()],
        },
        Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    names
        .into_iter()
        .filter_map(|name| blocks.default_state(name))
        .collect()
}

fn rotate(
    blocks: &BlockTable,
    state: State,
    fixed: Option<Direction>,
    random: &mut DecorationRandom,
) -> State {
    if blocks.property(state, "axis").is_some() {
        let axis = match fixed {
            Some(Direction::East | Direction::West) => "x",
            Some(Direction::Up | Direction::Down) => "y",
            Some(Direction::North | Direction::South) => "z",
            None => ["x", "y", "z"][random.next_int_bounded(3) as usize % 3],
        };
        blocks.with(state, "axis", axis)
    } else if blocks.property(state, "facing").is_some() {
        let facing = match fixed {
            Some(direction) => direction_name(direction),
            None => ["north", "east", "south", "west"][random.next_int_bounded(4) as usize % 4],
        };
        blocks.with(state, "facing", facing)
    } else {
        state
    }
}
