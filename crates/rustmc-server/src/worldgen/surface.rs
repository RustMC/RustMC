//! Surface material rules on block states: grass, sand, deepslate, bedrock
//! and the rest of what replaces bare stone.
//!
//! Why: the rules are data and can ask for biome, noise, depth and water at
//! every stone block. Nearly all stone lies deep underground, where only the
//! height matters, so each height's answer is worked out once and the full
//! rules run only near the surface.
//! Done: every rule and condition the Overworld uses, with the answers for
//! deep rows prepared in advance. Not done: the extra pillars of eroded
//! badlands and the icebergs of frozen oceans, which are not rules.
//!
//! Sources: minecraft.wiki `Surface rule`; the official material rules;
//! behaviour checked against `crate::vanilla::surface`.

use std::collections::HashMap;

use super::biomes::BiomeTable;
use super::blocks::{BlockTable, State};
use super::chunk::{HEIGHT, MIN_Y};
use super::noise::ColumnNoise;
use crate::vanilla::random::PositionalRandomFactory;
use crate::vanilla::surface::{Condition, Rule, SurfaceRules};

/// Rows below the estimated surface that still get the full rules.
const SURFACE_MARGIN: i32 = 8;
/// Most biomes a placement table may have for the bit sets used here.
const MOST_BIOMES: usize = 128;

/// A set of biome numbers.
pub type BiomeSet = u128;

#[derive(Debug, Clone)]
enum Test {
    Biome(BiomeSet),
    /// A noise by number within inclusive bounds; three-dimensional or not.
    Noise {
        noise: u8,
        min: f64,
        max: f64,
        solid: bool,
    },
    /// Certain below `from`, impossible from `to` up, random between.
    Fade {
        random: u8,
        from: i32,
        to: i32,
    },
    YAbove {
        y: i32,
        by_depth: i32,
        add_stone: bool,
    },
    Water {
        offset: i32,
        by_depth: i32,
        add_stone: bool,
    },
    StoneDepth {
        offset: i32,
        add_depth: bool,
        spread: i32,
        ceiling: bool,
    },
    Steep,
    Hole,
    Not(Box<Test>),
    AboveEstimate,
}

#[derive(Debug, Clone)]
enum Step {
    All(Vec<Step>),
    If(Test, Box<Step>),
    Place(State),
    Bands,
}

/// What a row far below the surface becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deep {
    State(State),
    /// Depends on the exact position.
    Ask,
}

/// The compiled rules of one dimension.
#[derive(Debug)]
pub struct Surface {
    root: Step,
    noises: Vec<ColumnNoise>,
    randoms: Vec<PositionalRandomFactory>,
    depth_noise: ColumnNoise,
    spread_noise: ColumnNoise,
    band_noise: ColumnNoise,
    bands: Vec<State>,
    positional: PositionalRandomFactory,
    stone: State,
    /// Answers for rows below the surface when no biome in
    /// [`Surface::deep_biomes`] is near.
    pub deep: [Deep; HEIGHT],
    pub deep_biomes: BiomeSet,
    /// As `deep`, for rows above the estimated surface with more than
    /// the surface depth and `INNER` solid blocks above and below them.
    pub inner: [Deep; HEIGHT],
    pub inner_biomes: BiomeSet,
}

/// Noise values remembered per column; more than any pack uses.
const MOST_NOISES: usize = 16;

/// One column being surfaced.
pub struct Spot<'a> {
    pub x: i32,
    pub z: i32,
    /// The estimated surface under this column.
    pub estimate: i32,
    /// Height differences east minus west and south minus north.
    pub slope: (i32, i32),
    /// The biome at a height of this column.
    pub biome: &'a mut dyn FnMut(i32) -> u16,
    depth: i32,
    spread: Option<f64>,
    noise: [Option<f64>; MOST_NOISES],
    row_biome: Option<(i32, u16)>,
    pub y: i32,
    pub stone_above: i32,
    pub stone_below: i32,
    pub water: Option<i32>,
}

impl Surface {
    pub fn compile(
        rules: &SurfaceRules,
        blocks: &BlockTable,
        biomes: &BiomeTable,
        stone: State,
    ) -> Result<Self, String> {
        let mut compiler = Compiler {
            rules,
            blocks,
            biomes,
            noise_numbers: HashMap::new(),
            random_numbers: HashMap::new(),
            noises: Vec::new(),
            randoms: Vec::new(),
        };
        let root = compiler.step(&rules.root)?;
        let (noises, randoms) = (compiler.noises, compiler.randoms);
        if noises.len() > MOST_NOISES {
            return Err(format!("{} surface noises", noises.len()));
        }
        let mut surface = Self {
            root,
            noises,
            randoms,
            depth_noise: ColumnNoise::new(&rules.surface_noise),
            spread_noise: ColumnNoise::new(&rules.surface_secondary_noise),
            band_noise: ColumnNoise::new(&rules.clay_bands_offset_noise),
            bands: rules
                .clay_bands
                .iter()
                .map(|name| {
                    blocks
                        .default_state(name)
                        .ok_or_else(|| format!("unknown block {name}"))
                })
                .collect::<Result<_, _>>()?,
            positional: rules.positional,
            stone,
            deep: [Deep::Ask; HEIGHT],
            deep_biomes: 0,
            inner: [Deep::Ask; HEIGHT],
            inner_biomes: 0,
        };
        (surface.deep, surface.deep_biomes) = table(&surface.root, Place::Below, stone);
        (surface.inner, surface.inner_biomes) = table(&surface.root, Place::Inside, stone);
        Ok(surface)
    }

    /// Starts a column. `slope` and `biome` are read only when a rule asks.
    pub fn spot<'a>(
        &self,
        x: i32,
        z: i32,
        estimate: i32,
        slope: (i32, i32),
        biome: &'a mut dyn FnMut(i32) -> u16,
    ) -> Spot<'a> {
        let noise = f64::from(self.depth_noise.get(f64::from(x), 0.0, f64::from(z)));
        let jitter = self.positional.at(x, 0, z).next_double();
        Spot {
            x,
            z,
            estimate,
            slope,
            biome,
            depth: (noise * 2.75 + 3.0 + jitter * 0.25) as i32,
            spread: None,
            noise: [None; MOST_NOISES],
            row_biome: None,
            y: 0,
            stone_above: 0,
            stone_below: 0,
            water: None,
        }
    }

    /// The block for the spot's current row; stone when no rule applies.
    pub fn block(&self, spot: &mut Spot<'_>) -> State {
        self.run(&self.root, spot).unwrap_or(self.stone)
    }

    /// The block of the spot's row when its height and biome decide it.
    #[inline]
    pub fn settled(&self, spot: &mut Spot<'_>) -> Option<State> {
        let row = (spot.y - MIN_Y) as usize;
        let (table, biomes) = if spot.y < spot.floor() {
            (&self.deep, self.deep_biomes)
        } else if spot.stone_above.min(spot.stone_below) > INNER + spot.depth.max(0) {
            (&self.inner, self.inner_biomes)
        } else {
            return None;
        };
        match table.get(row)? {
            Deep::State(state) if biomes == 0 || biomes >> spot.biome() & 1 == 0 => Some(*state),
            _ => None,
        }
    }

    fn run(&self, step: &Step, spot: &mut Spot<'_>) -> Option<State> {
        match step {
            Step::All(steps) => steps.iter().find_map(|step| self.run(step, spot)),
            Step::If(test, then) => {
                if self.test(test, spot) {
                    self.run(then, spot)
                } else {
                    None
                }
            }
            Step::Place(state) => Some(*state),
            Step::Bands => {
                let shift = self
                    .band_noise
                    .get(f64::from(spot.x), 0.0, f64::from(spot.z))
                    * 4.0;
                let row = spot.y + (shift + 0.5).floor() as i32;
                self.bands
                    .get(row.rem_euclid(self.bands.len().max(1) as i32) as usize)
                    .copied()
            }
        }
    }

    fn test(&self, test: &Test, spot: &mut Spot<'_>) -> bool {
        match test {
            Test::Biome(set) => set >> spot.biome() & 1 != 0,
            Test::Noise {
                noise,
                min,
                max,
                solid,
            } => {
                let at = usize::from(*noise);
                let sample = |y: i32| {
                    f64::from(self.noises[at].get(
                        f64::from(spot.x),
                        f64::from(y),
                        f64::from(spot.z),
                    ))
                };
                let value = if *solid {
                    sample(spot.y)
                } else {
                    match spot.noise[at] {
                        Some(value) => value,
                        None => {
                            let value = sample(0);
                            spot.noise[at] = Some(value);
                            value
                        }
                    }
                };
                (*min..=*max).contains(&value)
            }
            Test::Fade { random, from, to } => {
                if spot.y <= *from {
                    return true;
                }
                if spot.y >= *to {
                    return false;
                }
                let chance = 1.0 - f64::from(spot.y - from) / f64::from(to - from);
                let mut random = self.randoms[usize::from(*random)].at(spot.x, spot.y, spot.z);
                f64::from(random.next_float()) < chance
            }
            Test::YAbove {
                y,
                by_depth,
                add_stone,
            } => {
                let stone = if *add_stone { spot.stone_above } else { 0 };
                spot.y + stone >= y + spot.depth * by_depth
            }
            Test::Water {
                offset,
                by_depth,
                add_stone,
            } => spot.water.is_none_or(|water| {
                let stone = if *add_stone { spot.stone_above } else { 0 };
                spot.y + stone >= water + offset + spot.depth * by_depth
            }),
            Test::StoneDepth {
                offset,
                add_depth,
                spread,
                ceiling,
            } => {
                let run = if *ceiling {
                    spot.stone_below
                } else {
                    spot.stone_above
                };
                let depth = if *add_depth { spot.depth } else { 0 };
                let spread = if *spread == 0 {
                    0
                } else {
                    let noise = *spot.spread.get_or_insert_with(|| {
                        f64::from(
                            self.spread_noise
                                .get(f64::from(spot.x), 0.0, f64::from(spot.z)),
                        )
                    });
                    ((noise + 1.0) * f64::from(*spread) / 2.0) as i32
                };
                run <= 1 + offset + depth + spread
            }
            // Steep faces are those falling to the west or rising south.
            Test::Steep => spot.slope.0 <= -4 || spot.slope.1 >= 4,
            Test::Hole => spot.depth <= 0,
            Test::Not(inner) => !self.test(inner, spot),
            Test::AboveEstimate => spot.y >= spot.floor(),
        }
    }
}

impl Spot<'_> {
    /// The biome at the current row.
    fn biome(&mut self) -> u16 {
        match self.row_biome {
            Some((y, biome)) if y == self.y => biome,
            _ => {
                let biome = (self.biome)(self.y);
                self.row_biome = Some((self.y, biome));
                biome
            }
        }
    }

    /// Lowest row that counts as surface.
    pub fn floor(&self) -> i32 {
        self.estimate + self.depth - SURFACE_MARGIN
    }
}

struct Compiler<'a> {
    rules: &'a SurfaceRules,
    blocks: &'a BlockTable,
    biomes: &'a BiomeTable,
    noise_numbers: HashMap<String, u8>,
    random_numbers: HashMap<String, u8>,
    noises: Vec<ColumnNoise>,
    randoms: Vec<PositionalRandomFactory>,
}

impl Compiler<'_> {
    fn step(&mut self, rule: &Rule) -> Result<Step, String> {
        Ok(match rule {
            Rule::Sequence(rules) => {
                let mut steps = Vec::new();
                for rule in rules {
                    match self.step(rule)? {
                        Step::All(inner) => steps.extend(inner),
                        step => steps.push(step),
                    }
                }
                Step::All(steps)
            }
            Rule::Condition {
                condition,
                then_run,
            } => Step::If(self.condition(condition)?, Box::new(self.step(then_run)?)),
            Rule::Block(name) => Step::Place(
                self.blocks
                    .parse(&serde_json::Value::String(name.clone()))?,
            ),
            Rule::Bandlands => Step::Bands,
            // Veins are laid into the stone before the surface runs.
            Rule::OreVein { .. } => Step::All(Vec::new()),
        })
    }

    fn condition(&mut self, condition: &Condition) -> Result<Test, String> {
        Ok(match condition {
            Condition::Biome(names) => {
                let mut set = 0;
                for name in names {
                    if let Some(number) = self.biomes.number(name) {
                        if usize::from(number) >= MOST_BIOMES {
                            return Err("too many biomes".to_owned());
                        }
                        set |= 1 << number;
                    }
                }
                Test::Biome(set)
            }
            Condition::NoiseThreshold {
                noise,
                min,
                max,
                is_3d,
            } => {
                let number = match self.noise_numbers.get(noise) {
                    Some(number) => *number,
                    None => {
                        let stack = self
                            .rules
                            .noise
                            .get(noise)
                            .ok_or_else(|| format!("unknown noise {noise}"))?;
                        self.noises.push(ColumnNoise::new(stack));
                        let number = self.noises.len() as u8 - 1;
                        self.noise_numbers.insert(noise.clone(), number);
                        number
                    }
                };
                Test::Noise {
                    noise: number,
                    min: *min,
                    max: *max,
                    solid: *is_3d,
                }
            }
            Condition::VerticalGradient {
                random_name,
                true_at_and_below,
                false_at_and_above,
            } => {
                let next = self.randoms.len() as u8;
                let number = *self
                    .random_numbers
                    .entry(random_name.clone())
                    .or_insert_with(|| {
                        self.randoms.push(
                            self.rules
                                .positional
                                .from_hash_of(random_name)
                                .fork_positional(),
                        );
                        next
                    });
                Test::Fade {
                    random: number,
                    from: *true_at_and_below,
                    to: *false_at_and_above,
                }
            }
            Condition::YAbove {
                anchor_y,
                surface_depth_multiplier,
                add_stone_depth,
            } => Test::YAbove {
                y: *anchor_y,
                by_depth: *surface_depth_multiplier,
                add_stone: *add_stone_depth,
            },
            Condition::Water {
                offset,
                surface_depth_multiplier,
                add_stone_depth,
            } => Test::Water {
                offset: *offset,
                by_depth: *surface_depth_multiplier,
                add_stone: *add_stone_depth,
            },
            Condition::StoneDepth {
                offset,
                add_surface_depth,
                secondary_depth_range,
                ceiling,
            } => Test::StoneDepth {
                offset: *offset,
                add_depth: *add_surface_depth,
                spread: *secondary_depth_range,
                ceiling: *ceiling,
            },
            Condition::Steep => Test::Steep,
            Condition::Hole => Test::Hole,
            Condition::Not(inner) => Test::Not(Box::new(self.condition(inner)?)),
            Condition::AbovePreliminarySurface => Test::AboveEstimate,
        })
    }
}

/// Solid blocks beyond the surface depth at which a row counts as inside.
/// Biomes with rules that look deeper are asked block by block.
const INNER: i32 = 2;

enum Settled {
    Nothing,
    Is(State),
    Unknown,
}

/// Where a row lies, as far as a table of settled rows assumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Below the estimated surface.
    Below,
    /// Above it, but far from any floor or ceiling.
    Inside,
}

/// What each row gets where its height decides, and the biomes for which
/// that does not hold.
fn table(root: &Step, place: Place, stone: State) -> ([Deep; HEIGHT], BiomeSet) {
    let mut biomes = 0;
    let rows =
        std::array::from_fn(
            |row| match settle(root, MIN_Y + row as i32, place, &mut biomes) {
                Settled::Nothing => Deep::State(stone),
                Settled::Is(state) => Deep::State(state),
                Settled::Unknown => Deep::Ask,
            },
        );
    (rows, biomes)
}

/// What a step gives at a row, if the row alone decides. Biome tests that
/// lead anywhere count as failed and their biomes are added to `biomes`.
fn settle(step: &Step, y: i32, place: Place, biomes: &mut BiomeSet) -> Settled {
    match step {
        Step::Place(state) => Settled::Is(*state),
        Step::Bands => Settled::Unknown,
        Step::All(steps) => {
            for step in steps {
                match settle(step, y, place, biomes) {
                    Settled::Nothing => {}
                    other => return other,
                }
            }
            Settled::Nothing
        }
        Step::If(test, then) => {
            if certain(test, y, place) == Some(false) {
                return Settled::Nothing;
            }
            let then = settle(then, y, place, biomes);
            match (then, test) {
                (Settled::Nothing, _) => Settled::Nothing,
                (_, Test::Biome(set)) => {
                    *biomes |= set;
                    Settled::Nothing
                }
                (then, test) if certain(test, y, place) == Some(true) => then,
                _ => Settled::Unknown,
            }
        }
    }
}

fn certain(test: &Test, y: i32, place: Place) -> Option<bool> {
    match test {
        Test::AboveEstimate => Some(place == Place::Inside),
        Test::StoneDepth {
            offset, spread: 0, ..
        } if place == Place::Inside && *offset < INNER => Some(false),
        Test::YAbove {
            y: from,
            by_depth: 0,
            add_stone: false,
        } => Some(y >= *from),
        Test::Fade { from, .. } if y <= *from => Some(true),
        Test::Fade { to, .. } if y >= *to => Some(false),
        Test::Not(inner) => certain(inner, y, place).map(|value| !value),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
