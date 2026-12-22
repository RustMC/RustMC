//! Where the spawn of a new world goes: the search through the climate.
//!
//! Why: a fixed place can be the middle of an ocean. The climate formulas say
//! where land without rivers is, long before any chunk is made.
//! Done: the areas the official data asks for, the two rounds of circles, and
//! the choice of the point that fits best.
//! TODO: worlds whose spawn areas ask for a certain depth.
//!
//! Sources: minecraft.wiki `World spawn` (oldid 3937361: 66 points on circles
//! 512 blocks apart, then 862 on circles 32 apart around the best of them);
//! `spawn_target` in the official noise settings; which point of a circle
//! comes first and how climate weighs against distance were measured on 27
//! worlds of the official 26.3 server (docs/provenance/world-spawn.md).

use serde_json::Value;

use super::biomes::{Fixed, quantize};

/// Lowest and highest value a climate may have, for each of [`Fixed`].
type Area = [(i32, i32); 5];

/// Names of the climates in the official data, in the order of [`Fixed`].
const CLIMATES: [&str; 5] = [
    "minecraft:overworld/temperature",
    "minecraft:overworld/vegetation",
    "minecraft:overworld/continents",
    "minecraft:overworld/erosion",
    "minecraft:overworld/ridges",
];

/// Blocks between the circles of a round, and the radius of the last.
const ROUNDS: [(i32, i32); 2] = [(512, 2048), (32, 512)];

/// The climates a spawn should have: one of these areas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnAreas(Vec<Area>);

impl SpawnAreas {
    /// Reads `spawn_target` of a noise settings document.
    pub fn read(settings: &Value) -> Result<Self, String> {
        let areas = settings
            .get("spawn_target")
            .and_then(Value::as_array)
            .filter(|areas| !areas.is_empty())
            .ok_or("noise settings without spawn_target")?;
        areas.iter().map(area).collect::<Result<_, _>>().map(Self)
    }

    /// How far a climate is from the nearest area; 0 inside one.
    fn misfit(&self, climate: &Fixed) -> i64 {
        let gap = |((min, max), value): (&(i32, i32), &i32)| {
            let gap = i64::from((value - max).max(min - value).max(0));
            gap * gap
        };
        let distances = self
            .0
            .iter()
            .map(|area| area.iter().zip(climate).map(gap).sum());
        distances.min().unwrap_or(0)
    }

    /// The block column that fits best. Between equals the one nearer to the
    /// origin wins, then the one looked at first.
    pub fn search(&self, mut climate_at: impl FnMut(i32, i32) -> Fixed) -> (i32, i32) {
        let mut rate = |(x, z): (i32, i32)| {
            let from_origin = i64::from(x).pow(2) + i64::from(z).pow(2);
            (self.misfit(&climate_at(x, z)), from_origin)
        };
        let mut best = (0, 0);
        let mut rating = rate(best);
        for (step, last) in ROUNDS {
            for point in circles(best, step, last) {
                let found = rate(point);
                if found < rating {
                    (best, rating) = (point, found);
                }
            }
        }
        best
    }
}

fn area(value: &Value) -> Result<Area, String> {
    let fields = value.as_object().ok_or("a spawn area is not an object")?;
    if let Some(other) = fields.keys().find(|key| !CLIMATES.contains(&key.as_str())) {
        return Err(format!("a spawn area asks for {other}"));
    }
    let mut area = [(i32::MIN / 2, i32::MAX / 2); 5];
    for (bounds, name) in area.iter_mut().zip(CLIMATES) {
        let Some(value) = fields.get(name) else {
            continue;
        };
        let end = |at: usize| value.get(at).and_then(Value::as_f64);
        let (Some(min), Some(max)) = (end(0), end(1)) else {
            return Err(format!("{name} of a spawn area is not a range"));
        };
        *bounds = (quantize(min as f32), quantize(max as f32));
    }
    Ok(area)
}

/// Points on circles around `center`, about `step` blocks from each other.
fn circles(center: (i32, i32), step: i32, last: i32) -> impl Iterator<Item = (i32, i32)> {
    (1..=last / step).flat_map(move |ring| {
        let radius = f64::from(ring * step);
        let turn = 1.0 / f64::from(ring);
        (0..)
            .map(move |point| f64::from(point) * turn)
            .take_while(|angle| *angle < std::f64::consts::TAU)
            .map(move |angle| {
                (
                    center.0 + (angle.sin() * radius) as i32,
                    center.1 + (angle.cos() * radius) as i32,
                )
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inland() -> SpawnAreas {
        SpawnAreas::read(&serde_json::json!({ "spawn_target": [
            { "minecraft:overworld/continents": [-0.11, 1.0] }
        ] }))
        .expect("areas")
    }

    #[test]
    fn the_circles_have_the_published_number_of_points() {
        assert_eq!(1 + circles((0, 0), 512, 2048).count(), 66);
        assert_eq!(circles((0, 0), 32, 512).count(), 862);
        assert_eq!(circles((7, -3), 512, 2048).next(), Some((7, 509)));
    }

    #[test]
    fn a_world_that_fits_everywhere_spawns_at_the_origin() {
        assert_eq!(inland().search(|_, _| [0; 5]), (0, 0));
    }

    #[test]
    fn the_nearest_land_wins_over_the_ocean() {
        // Land lies east of x = 300 only.
        let found = inland().search(|x, _| [0, 0, if x > 300 { 0 } else { -5000 }, 0, 0]);
        assert!((301..=340).contains(&found.0), "{found:?}");
    }

    #[test]
    fn climate_decides_before_distance() {
        // Ocean everywhere, a little less deep far out.
        let found = inland().search(|x, _| [0, 0, if x > 1900 { -4999 } else { -5000 }, 0, 0]);
        assert!(found.0 > 1900, "{found:?}");
    }

    #[test]
    fn areas_that_cannot_be_understood_are_refused() {
        for target in [
            serde_json::json!([]),
            serde_json::json!([{ "minecraft:overworld/depth": [0.0, 1.0] }]),
            serde_json::json!([{ "minecraft:overworld/ridges": 1.0 }]),
        ] {
            let settings = serde_json::json!({ "spawn_target": target });
            assert!(SpawnAreas::read(&settings).is_err(), "{settings}");
        }
    }
}
