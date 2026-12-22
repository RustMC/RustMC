//! Which piece of which chunk is made next.
//!
//! Why: a finished chunk needs its neighbours' earlier stages, and a worker
//! that waits for another worker is a wasted core. Here every stage of every
//! chunk is a task of its own that becomes ready when its inputs exist, so
//! workers only ever pick up work that can be done at once and nothing is
//! made twice.
//! Done: four stages with their 3x3 inputs, the order chunks were asked for,
//! cancelling chunks nobody wants any more with the stages only they needed,
//! and a limit on finished pieces kept for later neighbours.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use rustc_hash::FxHashMap;

/// A chunk position.
pub type Position = (i32, i32);

/// The stages of a chunk in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Stone, caves, water and surface; needs nothing.
    Terrain,
    /// Ores, trees and plants; needs the terrain of 3x3 chunks.
    Decorate,
    /// Terrain with everything the nine decorations around wrote.
    Finish,
    /// Light and packet; needs 3x3 finished chunks.
    Send,
}

/// One input of a task.
type Need = (Position, Stage);

fn around((x, z): Position) -> impl Iterator<Item = Position> {
    (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| (x + dx, z + dz)))
}

/// The inputs of a stage, the 3x3 ones row by row from the north-west.
fn needs(position: Position, stage: Stage) -> Vec<Need> {
    match stage {
        Stage::Terrain => Vec::new(),
        Stage::Decorate => around(position).map(|p| (p, Stage::Terrain)).collect(),
        Stage::Finish => {
            let mut needs = vec![(position, Stage::Terrain)];
            needs.extend(around(position).map(|p| (p, Stage::Decorate)));
            needs
        }
        Stage::Send => around(position).map(|p| (p, Stage::Finish)).collect(),
    }
}

/// The stages that read a stage, and whether they do so from all chunks
/// around or only from their own.
fn readers(stage: Stage) -> &'static [(Stage, bool)] {
    match stage {
        Stage::Terrain => &[(Stage::Decorate, true), (Stage::Finish, false)],
        Stage::Decorate => &[(Stage::Finish, true)],
        Stage::Finish => &[(Stage::Send, true)],
        Stage::Send => &[],
    }
}

#[derive(Debug)]
enum Progress<T> {
    /// Not asked for, or made and dropped again.
    Absent,
    /// Asked for, with this many inputs still missing.
    Waiting(u8),
    Running,
    Made(T),
}

#[derive(Debug)]
struct Piece<T> {
    progress: Progress<T>,
    /// Asked-for tasks that will read this piece.
    readers: u8,
    priority: u64,
    /// When the piece last became unused.
    idle_since: u64,
    /// Takes the place of what the running task makes.
    replacement: Option<T>,
}

/// A task ready to run, with its inputs in the order of [`Stage`]'s needs.
#[derive(Debug)]
pub struct Task<T> {
    pub position: Position,
    pub stage: Stage,
    pub inputs: Vec<T>,
}

/// The state of every chunk being made. `T` is a cheap handle to a piece.
#[derive(Debug)]
pub struct Schedule<T> {
    pieces: FxHashMap<Need, Piece<T>>,
    /// Ready tasks: earliest request first, later stages before earlier.
    ready: BinaryHeap<Reverse<(u64, Reverse<Stage>, Position)>>,
    idle: VecDeque<(u64, Need)>,
    asked: u64,
    clock: u64,
    /// Unused pieces kept in case a new neighbour needs them.
    keep: usize,
}

impl<T: Clone> Schedule<T> {
    pub fn new(keep: usize) -> Self {
        Self {
            pieces: FxHashMap::default(),
            ready: BinaryHeap::new(),
            idle: VecDeque::new(),
            asked: 0,
            clock: 0,
            keep,
        }
    }

    /// Asks for a chunk to be sent.
    pub fn ask(&mut self, position: Position) {
        self.asked += 1;
        self.want((position, Stage::Send), self.asked);
    }

    fn want(&mut self, need: Need, priority: u64) {
        if self
            .pieces
            .get(&need)
            .is_some_and(|piece| !matches!(piece.progress, Progress::Absent))
        {
            return;
        }
        let mut missing = 0;
        for input in needs(need.0, need.1) {
            self.want(input, priority);
            if let Some(piece) = self.pieces.get_mut(&input) {
                piece.readers += 1;
                missing += u8::from(!matches!(piece.progress, Progress::Made(_)));
            }
        }
        let piece = self.pieces.entry(need).or_insert(Piece {
            progress: Progress::Absent,
            readers: 0,
            priority,
            idle_since: 0,
            replacement: None,
        });
        piece.progress = Progress::Waiting(missing);
        piece.priority = priority;
        if missing == 0 {
            self.ready
                .push(Reverse((priority, Reverse(need.1), need.0)));
        }
    }

    /// Gives up on a chunk that is not being sent yet. Stages that no other
    /// chunk needs are dropped with it; the ones at work are finished.
    pub fn cancel(&mut self, position: Position) {
        let mut unwanted = vec![(position, Stage::Send)];
        while let Some(need) = unwanted.pop() {
            let Some(piece) = self.pieces.get_mut(&need) else {
                continue;
            };
            if !matches!(piece.progress, Progress::Waiting(_)) {
                continue;
            }
            self.pieces.remove(&need);
            for input in needs(need.0, need.1) {
                let Some(piece) = self.pieces.get_mut(&input) else {
                    continue;
                };
                piece.readers -= 1;
                if piece.readers > 0 {
                    continue;
                }
                match piece.progress {
                    Progress::Waiting(_) => unwanted.push(input),
                    Progress::Made(_) => self.retire(input),
                    Progress::Absent | Progress::Running => {}
                }
            }
        }
    }

    /// Whether a queued task still has to be done: it may have been
    /// cancelled, and asked for again since.
    fn is_due(&self, need: Need, priority: u64) -> bool {
        self.pieces.get(&need).is_some_and(|piece| {
            piece.priority == priority && matches!(piece.progress, Progress::Waiting(0))
        })
    }

    /// Takes the most urgent task whose inputs are all there.
    pub fn take(&mut self) -> Option<Task<T>> {
        let (stage, position) = loop {
            let Reverse((priority, Reverse(stage), position)) = self.ready.pop()?;
            if self.is_due((position, stage), priority) {
                break (stage, position);
            }
        };
        let inputs = needs(position, stage)
            .iter()
            .filter_map(|input| match &self.pieces.get(input)?.progress {
                Progress::Made(value) => Some(value.clone()),
                _ => None,
            })
            .collect();
        if let Some(piece) = self.pieces.get_mut(&(position, stage)) {
            piece.progress = Progress::Running;
        }
        Some(Task {
            position,
            stage,
            inputs,
        })
    }

    /// Records a finished task and returns how many new tasks became ready.
    /// `value` is `None` for the last stage, which nothing reads.
    pub fn finish(&mut self, position: Position, stage: Stage, value: Option<T>) -> usize {
        let need = (position, stage);
        for input in needs(position, stage) {
            self.release(input);
        }
        let unused = match self.pieces.get_mut(&need) {
            Some(piece) => {
                let value = piece.replacement.take().or(value);
                piece.progress = value.map_or(Progress::Absent, Progress::Made);
                piece.readers == 0
            }
            None => false,
        };
        if unused {
            self.retire(need);
        }
        let mut woken = 0;
        for &(next, wide) in readers(stage) {
            let reach = if wide { 0..9 } else { 4..5 };
            for reader in around(position).skip(reach.start).take(reach.len()) {
                let Some(piece) = self.pieces.get_mut(&(reader, next)) else {
                    continue;
                };
                let Progress::Waiting(missing) = &mut piece.progress else {
                    continue;
                };
                *missing -= 1;
                if *missing == 0 {
                    self.ready
                        .push(Reverse((piece.priority, Reverse(next), reader)));
                    woken += 1;
                }
            }
        }
        woken
    }

    /// Whether a piece is made or being made, so that a change to what it was
    /// made from has to be passed on with [`Self::replace`].
    pub fn holds(&self, position: Position, stage: Stage) -> bool {
        self.pieces
            .get(&(position, stage))
            .is_some_and(|piece| matches!(piece.progress, Progress::Made(_) | Progress::Running))
    }

    /// Puts `value` in the place of a piece that is made or being made.
    /// Tasks that already run keep the old one.
    pub fn replace(&mut self, position: Position, stage: Stage, value: T) {
        if let Some(piece) = self.pieces.get_mut(&(position, stage)) {
            match &mut piece.progress {
                Progress::Made(old) => *old = value,
                Progress::Running => piece.replacement = Some(value),
                Progress::Absent | Progress::Waiting(_) => {}
            }
        }
    }

    fn release(&mut self, input: Need) {
        if let Some(piece) = self.pieces.get_mut(&input) {
            piece.readers -= 1;
            if piece.readers == 0 {
                self.retire(input);
            }
        }
    }

    /// Queues an unused piece for dropping and drops the oldest ones.
    fn retire(&mut self, need: Need) {
        self.clock += 1;
        if let Some(piece) = self.pieces.get_mut(&need) {
            piece.idle_since = self.clock;
        }
        self.idle.push_back((self.clock, need));
        self.drop_oldest();
    }

    /// Changes how many unused pieces are kept.
    pub fn set_keep(&mut self, keep: usize) {
        self.keep = keep;
        self.drop_oldest();
    }

    /// Drops unused pieces until no more than allowed are left.
    fn drop_oldest(&mut self) {
        while self.idle.len() > self.keep {
            let Some((since, need)) = self.idle.pop_front() else {
                return;
            };
            let unused = self.pieces.get(&need).is_some_and(|piece| {
                piece.idle_since == since
                    && piece.readers == 0
                    && matches!(piece.progress, Progress::Made(_) | Progress::Absent)
            });
            if unused {
                self.pieces.remove(&need);
            }
        }
    }

    /// Pieces known at the moment, made or not.
    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }
}

#[cfg(test)]
mod tests;
