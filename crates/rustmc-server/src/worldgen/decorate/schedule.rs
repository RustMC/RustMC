//! The order in which a step's features run, and the number each one gets.
//!
//! Why: a feature's random stream is seeded with its number within its step,
//! and that number comes from one ordering over every biome the dimension can
//! have. All features move when the ordering is wrong.
//! Done: the ordering of the older `vanilla::feature` engine, over ids:
//! biomes contribute chains, the chains are sorted topologically depth first,
//! and biomes that contradict the rest are dropped one at a time, within a
//! budget. Not done: nothing known.
//!
//! Sources: docs/PROVENANCE.md (feature order); minecraft.wiki `Biome
//! definition`.

use std::collections::{BTreeMap, HashMap};

/// A feature in a generation step, ordered by step first.
type Node = (usize, usize);

/// Rebuilds tried before giving up on contradicting biomes.
const MAX_RETRIES: usize = 8;

/// Per step, the feature ids in the order they run.
pub type Steps = Vec<Vec<String>>;

/// Orders the features of some biomes, each given as ids per step.
pub fn order(biomes: &[Vec<Vec<String>>]) -> Option<Steps> {
    let chosen: Vec<usize> = (0..biomes.len()).collect();
    retry(biomes, &chosen, &mut { MAX_RETRIES })
}

fn retry(biomes: &[Vec<Vec<String>>], chosen: &[usize], left: &mut usize) -> Option<Steps> {
    if let Some(steps) = attempt(biomes, chosen) {
        return Some(steps);
    }
    for skipped in 0..chosen.len() {
        if *left == 0 {
            return None;
        }
        *left -= 1;
        let mut fewer = chosen.to_vec();
        fewer.remove(skipped);
        if let Some(steps) = retry(biomes, &fewer, left) {
            return Some(steps);
        }
    }
    None
}

fn attempt(biomes: &[Vec<Vec<String>>], chosen: &[usize]) -> Option<Steps> {
    // Features are numbered by first appearance.
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    let mut names: Vec<&str> = Vec::new();
    let mut edges: BTreeMap<Node, Vec<Node>> = BTreeMap::new();
    let mut width = 0;
    for biome in chosen.iter().filter_map(|index| biomes.get(*index)) {
        width = width.max(biome.len());
        let mut previous: Option<Node> = None;
        for (step, features) in biome.iter().enumerate() {
            for id in features {
                let number = *numbers.entry(id).or_insert_with(|| {
                    names.push(id);
                    names.len() - 1
                });
                let node = (step, number);
                edges.entry(node).or_default();
                if let Some(previous) = previous {
                    edges.entry(previous).or_default().push(node);
                }
                previous = Some(node);
            }
        }
    }
    for next in edges.values_mut() {
        next.sort_unstable();
        next.dedup();
    }
    let mut steps: Steps = vec![Vec::new(); width];
    for (step, number) in sort(&edges)? {
        steps[step].push(names[number].to_owned());
    }
    Some(steps)
}

/// Every node before those it points to; none when the edges form a circle.
fn sort(edges: &BTreeMap<Node, Vec<Node>>) -> Option<Vec<Node>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Open,
        Done,
    }
    let mut marks: HashMap<Node, Mark> = HashMap::new();
    let mut done = Vec::with_capacity(edges.len());
    for root in edges.keys() {
        if marks.contains_key(root) {
            continue;
        }
        marks.insert(*root, Mark::Open);
        let mut path = vec![(*root, 0)];
        while let Some((node, cursor)) = path.last_mut() {
            let next = edges.get(node).and_then(|next| next.get(*cursor)).copied();
            *cursor += 1;
            match next {
                Some(next) => match marks.get(&next) {
                    Some(Mark::Open) => return None,
                    Some(Mark::Done) => {}
                    None => {
                        marks.insert(next, Mark::Open);
                        path.push((next, 0));
                    }
                },
                None => {
                    marks.insert(*node, Mark::Done);
                    done.push(*node);
                    path.pop();
                }
            }
        }
    }
    done.reverse();
    Some(done)
}
