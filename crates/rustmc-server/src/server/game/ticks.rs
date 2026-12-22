//! Scheduled block and fluid ticks: time-ordered updates for loaded chunks,
//! saved in the official 26.3 chunk NBT format (`block_ticks`, `fluid_ticks`).
//!
//! Why: water, lava and falling blocks act a fixed number of ticks after a
//! change, in a deterministic order, and must pick up where they left off
//! after a chunk unloads or the server restarts.
//! Done: separate block and fluid tick queues ordered by `(trigger_tick,
//! priority, sub_tick_order)`, deduplication per `(position, target)`,
//! per-tick work limit (65,536 per queue), loaded-chunk guard, chunk NBT
//! save/load/unload synchronization, neighbor scheduling from `set_block`,
//! fluid tick execution, and falling-block tick execution.
//! TODO: redstone, crops and other blocks that act on scheduled ticks.
//!
//! Sources: minecraft.wiki `Tick#Scheduled tick` (ordering by trigger tick,
//! priority and insertion order; 65,536 ticks per game tick limit; separate
//! block and fluid tick lists). NBT schema (`block_ticks` / `fluid_ticks`
//! entries `{i, p, t, x, y, z}` with relative delay `t`) and delays (water 5,
//! Overworld lava 30, sand/gravel/red_sand/anvil 2, dragon_egg 5) were
//! measured on the official 26.3 server (docs/PROVENANCE.md).

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::Game;
use crate::server::world::column::SavedTick;

/// Maximum scheduled ticks executed per queue (blocks or fluids) in one game
/// tick, matching vanilla's `LevelTicks` cap.
pub const MAX_TICKS_PER_GAME_TICK: usize = 65_536;
/// Normal tick priority (`TickPriority.NORMAL`).
pub const NORMAL_PRIORITY: i32 = 0;
/// Delay in game ticks for water and waterlogged blocks (measured on 26.3).
pub const WATER_TICK_DELAY: u64 = 5;
/// Delay in game ticks for lava in the Overworld (measured on 26.3).
pub const LAVA_OVERWORLD_TICK_DELAY: u64 = 30;
/// Delay in game ticks before sand, gravel, concrete powder and anvils check
/// whether to fall (measured on 26.3).
pub const FALLING_BLOCK_DELAY: u64 = 2;
/// Delay in game ticks before a dragon egg checks whether to fall (measured on 26.3).
pub const DRAGON_EGG_DELAY: u64 = 5;

/// Six orthogonal neighbor offsets in vanilla's `NeighborUpdater.UPDATE_ORDER`
/// (west, east, down, up, north, south).
pub const NEIGHBORS: [(i32, i32, i32); 6] = [
    (-1, 0, 0),
    (1, 0, 0),
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
];

/// Minimum heap size before lazy stale-entry compaction runs.
const COMPACT_FLOOR: usize = 1_024;
/// Stale-to-live heap ratio that triggers compaction.
const COMPACT_RATIO: usize = 4;

/// One scheduled block or fluid tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledTick {
    pub target: String,
    pub pos: (i32, i32, i32),
    pub trigger_tick: u64,
    pub priority: i32,
    pub sub_tick_order: u64,
}

impl ScheduledTick {
    fn sort_key(&self) -> (u64, i32, u64) {
        (self.trigger_tick, self.priority, self.sub_tick_order)
    }
}

/// Wrapper that turns `BinaryHeap` into a min-heap ordered by vanilla's
/// `(trigger_tick, priority, sub_tick_order)`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeapEntry(ScheduledTick);

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.sort_key().cmp(&self.0.sort_key())
    }
}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn chunk_pos((x, _, z): (i32, i32, i32)) -> (i32, i32) {
    (x.div_euclid(16), z.div_euclid(16))
}

type ChunkTicks = HashMap<((i32, i32, i32), String), ScheduledTick>;

/// One deduplicated, time-ordered scheduled tick queue (either blocks or fluids).
#[derive(Debug, Default)]
pub struct TickQueue {
    heap: BinaryHeap<HeapEntry>,
    by_chunk: HashMap<(i32, i32), ChunkTicks>,
    next_order: u64,
    pending: usize,
}

impl TickQueue {
    /// Schedules `(pos, target)` for `trigger_tick` with `priority`.
    /// Returns `false` if an entry for `(pos, target)` is already pending,
    /// preserving the earlier schedule just as vanilla does.
    pub fn schedule(
        &mut self,
        pos: (i32, i32, i32),
        target: String,
        trigger_tick: u64,
        priority: i32,
    ) -> bool {
        let chunk = chunk_pos(pos);
        let entry_key = (pos, target.clone());
        let chunk_map = self.by_chunk.entry(chunk).or_default();
        if chunk_map.contains_key(&entry_key) {
            return false;
        }
        let sub_tick_order = self.next_order;
        self.next_order = self.next_order.wrapping_add(1);
        let tick = ScheduledTick {
            target,
            pos,
            trigger_tick,
            priority,
            sub_tick_order,
        };
        chunk_map.insert(entry_key, tick.clone());
        self.heap.push(HeapEntry(tick));
        self.pending += 1;
        true
    }

    /// Whether `(pos, target)` currently has a pending tick.
    #[cfg(test)]
    pub fn has_scheduled(&self, pos: (i32, i32, i32), target: &str) -> bool {
        let chunk = chunk_pos(pos);
        self.by_chunk
            .get(&chunk)
            .is_some_and(|map| map.contains_key(&(pos, target.to_owned())))
    }

    /// Total pending ticks across all loaded chunks.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.pending
    }

    /// Whether no ticks are pending.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.pending == 0
    }

    /// Removes and returns up to `limit` ticks whose `trigger_tick <= current_tick`,
    /// ordered by `(trigger_tick, priority, sub_tick_order)`.
    /// Entries whose chunk is not loaded according to `is_loaded` are dropped
    /// rather than executed.
    pub fn drain_due(
        &mut self,
        current_tick: u64,
        limit: usize,
        is_loaded: impl Fn((i32, i32)) -> bool,
    ) -> Vec<ScheduledTick> {
        let mut due = Vec::new();
        while due.len() < limit {
            let Some(top) = self.heap.peek() else {
                break;
            };
            if top.0.trigger_tick > current_tick {
                break;
            }
            let Some(HeapEntry(tick)) = self.heap.pop() else {
                break;
            };
            let chunk = chunk_pos(tick.pos);
            let key = (tick.pos, tick.target.clone());
            let live = self
                .by_chunk
                .get(&chunk)
                .and_then(|map| map.get(&key))
                .is_some_and(|stored| stored.sub_tick_order == tick.sub_tick_order);
            if !live {
                continue;
            }
            if let Some(map) = self.by_chunk.get_mut(&chunk) {
                map.remove(&key);
                if map.is_empty() {
                    self.by_chunk.remove(&chunk);
                }
            }
            self.pending = self.pending.saturating_sub(1);
            if is_loaded(chunk) {
                due.push(tick);
            }
        }
        self.compact_if_sparse();
        due
    }

    /// Snapshots all pending ticks belonging to `chunk` in vanilla execution
    /// order, with delays relative to `current_tick`.
    pub fn snapshot_chunk(&self, chunk: (i32, i32), current_tick: u64) -> Vec<SavedTick> {
        let Some(map) = self.by_chunk.get(&chunk) else {
            return Vec::new();
        };
        let mut ticks: Vec<&ScheduledTick> = map.values().collect();
        ticks.sort_by_key(|tick| tick.sort_key());
        ticks
            .into_iter()
            .map(|tick| {
                let delta = (tick.trigger_tick as i128 - current_tick as i128)
                    .clamp(i128::from(i32::MIN), i128::from(i32::MAX))
                    as i32;
                SavedTick {
                    target: tick.target.clone(),
                    x: tick.pos.0,
                    y: tick.pos.1,
                    z: tick.pos.2,
                    delay: delta,
                    priority: tick.priority,
                }
            })
            .collect()
    }

    /// Restores ticks loaded from `chunk`'s NBT, converting relative delays
    /// against `current_tick` and preserving saved order.
    pub fn load_chunk(&mut self, chunk: (i32, i32), ticks: &[SavedTick], current_tick: u64) {
        for saved in ticks {
            let pos = (saved.x, saved.y, saved.z);
            if chunk_pos(pos) != chunk {
                continue;
            }
            let trigger_tick = if saved.delay >= 0 {
                current_tick.saturating_add(saved.delay as u64)
            } else {
                current_tick.saturating_sub(u64::from(saved.delay.unsigned_abs()))
            };
            self.schedule(pos, saved.target.clone(), trigger_tick, saved.priority);
        }
    }

    /// Drops all pending ticks for an unloaded `chunk`. Returns whether any
    /// ticks were removed.
    pub fn remove_chunk(&mut self, chunk: (i32, i32)) -> bool {
        let Some(removed) = self.by_chunk.remove(&chunk) else {
            return false;
        };
        self.pending = self.pending.saturating_sub(removed.len());
        self.compact_if_sparse();
        !removed.is_empty()
    }

    /// All chunks that currently hold at least one pending tick.
    pub fn chunks_with_ticks(&self) -> Vec<(i32, i32)> {
        self.by_chunk.keys().copied().collect()
    }

    fn compact_if_sparse(&mut self) {
        if self.heap.len() > self.pending.saturating_mul(COMPACT_RATIO) + COMPACT_FLOOR {
            self.heap = self
                .by_chunk
                .values()
                .flat_map(|map| map.values().cloned().map(HeapEntry))
                .collect();
        }
    }
}

/// Both scheduled tick lists owned by a world, matching vanilla's
/// `block_ticks` and `fluid_ticks`.
#[derive(Debug, Default)]
pub struct ScheduledTicks {
    pub blocks: TickQueue,
    pub fluids: TickQueue,
}

impl ScheduledTicks {
    /// All chunks that have at least one pending block or fluid tick.
    pub fn chunks_with_ticks(&self) -> HashSet<(i32, i32)> {
        let mut chunks: HashSet<(i32, i32)> = self.blocks.chunks_with_ticks().into_iter().collect();
        chunks.extend(self.fluids.chunks_with_ticks());
        chunks
    }
}

/// Returns the fluid tick target and delay for a block-state key, if it holds
/// water, lava or is waterlogged.
pub fn fluid_tick_for_state(state_name: &str) -> Option<(&'static str, u64)> {
    let (base, props) = match state_name.split_once('[') {
        Some((base, rest)) => (base, rest.trim_end_matches(']')),
        None => (state_name, ""),
    };
    match base {
        "minecraft:water" => {
            let source = props.is_empty() || props.split(',').any(|pair| pair == "level=0");
            let fluid = if source {
                "minecraft:water"
            } else {
                "minecraft:flowing_water"
            };
            Some((fluid, WATER_TICK_DELAY))
        }
        "minecraft:lava" => {
            let source = props.is_empty() || props.split(',').any(|pair| pair == "level=0");
            let fluid = if source {
                "minecraft:lava"
            } else {
                "minecraft:flowing_lava"
            };
            Some((fluid, LAVA_OVERWORLD_TICK_DELAY))
        }
        _ => {
            if props.split(',').any(|pair| pair == "waterlogged=true") {
                Some(("minecraft:water", WATER_TICK_DELAY))
            } else {
                None
            }
        }
    }
}

/// Returns the block tick target and delay for a gravity-affected block-state
/// key, if any.
pub fn block_tick_for_state(state_name: &str) -> Option<(&str, u64)> {
    let base = state_name
        .split_once('[')
        .map_or(state_name, |(base, _)| base);
    match base {
        "minecraft:sand"
        | "minecraft:red_sand"
        | "minecraft:gravel"
        | "minecraft:anvil"
        | "minecraft:chipped_anvil"
        | "minecraft:damaged_anvil" => Some((base, FALLING_BLOCK_DELAY)),
        "minecraft:dragon_egg" => Some((base, DRAGON_EGG_DELAY)),
        _ if base.ends_with("_concrete_powder") => Some((base, FALLING_BLOCK_DELAY)),
        _ => None,
    }
}

impl Game {
    /// Schedules a block tick if `pos`'s chunk is loaded and no duplicate is
    /// already queued.
    pub(super) fn schedule_block_tick(
        &mut self,
        pos: (i32, i32, i32),
        target: impl Into<String>,
        delay: u64,
        priority: i32,
    ) -> bool {
        let chunk = chunk_pos(pos);
        if !self.store.is_loaded(chunk) {
            return false;
        }
        let inserted = self.ticks.blocks.schedule(
            pos,
            target.into(),
            self.tick.saturating_add(delay),
            priority,
        );
        if inserted {
            self.store.mark_chunk_dirty(chunk);
        }
        inserted
    }

    /// Schedules a fluid tick if `pos`'s chunk is loaded and no duplicate is
    /// already queued.
    pub(super) fn schedule_fluid_tick(
        &mut self,
        pos: (i32, i32, i32),
        target: impl Into<String>,
        delay: u64,
        priority: i32,
    ) -> bool {
        let chunk = chunk_pos(pos);
        if !self.store.is_loaded(chunk) {
            return false;
        }
        let inserted = self.ticks.fluids.schedule(
            pos,
            target.into(),
            self.tick.saturating_add(delay),
            priority,
        );
        if inserted {
            self.store.mark_chunk_dirty(chunk);
        }
        inserted
    }

    /// Loads saved `block_ticks` and `fluid_ticks` from a chunk that just
    /// entered the store.
    pub(super) fn load_chunk_ticks(
        &mut self,
        chunk: (i32, i32),
        block_ticks: &[SavedTick],
        fluid_ticks: &[SavedTick],
    ) {
        self.ticks.blocks.load_chunk(chunk, block_ticks, self.tick);
        self.ticks.fluids.load_chunk(chunk, fluid_ticks, self.tick);
    }

    /// Drops pending ticks belonging to unloaded chunks.
    pub(super) fn unload_chunk_ticks(&mut self, chunks: &[(i32, i32)]) {
        for &chunk in chunks {
            self.ticks.blocks.remove_chunk(chunk);
            self.ticks.fluids.remove_chunk(chunk);
        }
    }

    /// Copies current pending ticks (with relative delays) onto every dirty or
    /// tick-bearing loaded column so the next `save_columns` writes them.
    pub(super) fn sync_chunk_ticks_for_save(&mut self) {
        let mut to_sync: HashSet<(i32, i32)> = self.store.dirty_positions().into_iter().collect();
        for chunk in self.ticks.chunks_with_ticks() {
            if self.store.is_loaded(chunk) {
                self.store.mark_chunk_dirty(chunk);
                to_sync.insert(chunk);
            }
        }
        for chunk in to_sync {
            let blocks = self.ticks.blocks.snapshot_chunk(chunk, self.tick);
            let fluids = self.ticks.fluids.snapshot_chunk(chunk, self.tick);
            self.store.set_column_ticks(chunk, blocks, fluids);
        }
    }

    /// Called by `set_block` after a block changes: checks immediate
    /// lava-water mixing and schedules ticks for `pos` and its six loaded
    /// orthogonal neighbors.
    pub(super) fn on_block_changed(
        &mut self,
        pos: (i32, i32, i32),
        _previous: Option<u32>,
        _state: u32,
    ) {
        self.drop_unsupported(pos);
        self.reshape_neighbours(pos);
        self.react_lava_with_water(pos);
        self.react_concrete_powder_with_water(pos);
        for (dx, dy, dz) in NEIGHBORS {
            let nbr = (pos.0 + dx, pos.1 + dy, pos.2 + dz);
            self.react_lava_with_water(nbr);
            self.react_concrete_powder_with_water(nbr);
        }
        self.schedule_for_position(pos);
        for (dx, dy, dz) in NEIGHBORS {
            self.schedule_for_position((pos.0 + dx, pos.1 + dy, pos.2 + dz));
        }
    }

    /// Inspects one loaded position and schedules any fluid or block tick it
    /// requires. Never loads or generates chunks.
    fn schedule_for_position(&mut self, pos: (i32, i32, i32)) {
        let Some(state) = self.store.block(pos.0, pos.1, pos.2) else {
            return;
        };
        let Some(name) = self.source.tables.state_name(state).map(str::to_owned) else {
            return;
        };
        if let Some((fluid, delay)) = fluid_tick_for_state(&name) {
            self.schedule_fluid_tick(pos, fluid, delay, NORMAL_PRIORITY);
        }
        if let Some((block, delay)) = block_tick_for_state(&name) {
            self.schedule_block_tick(pos, block, delay, NORMAL_PRIORITY);
        }
    }

    /// Executes due block ticks then due fluid ticks for the current game tick,
    /// capped at [`MAX_TICKS_PER_GAME_TICK`] per queue.
    pub(super) fn tick_scheduled(&mut self) {
        let tick = self.tick;
        let store = &self.store;
        let due_blocks = self
            .ticks
            .blocks
            .drain_due(tick, MAX_TICKS_PER_GAME_TICK, |c| store.is_loaded(c));
        for scheduled in due_blocks {
            self.store.mark_chunk_dirty(chunk_pos(scheduled.pos));
            self.run_block_tick(scheduled);
        }
        let store = &self.store;
        let due_fluids = self
            .ticks
            .fluids
            .drain_due(tick, MAX_TICKS_PER_GAME_TICK, |c| store.is_loaded(c));
        for scheduled in due_fluids {
            self.store.mark_chunk_dirty(chunk_pos(scheduled.pos));
            self.run_fluid_tick(scheduled);
        }
    }

    fn run_block_tick(&mut self, scheduled: ScheduledTick) {
        self.tick_falling_block(scheduled.pos, &scheduled.target);
    }

    fn run_fluid_tick(&mut self, scheduled: ScheduledTick) {
        self.tick_fluid(scheduled.pos, &scheduled.target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_by_trigger_tick_then_priority_then_insertion_order() {
        let mut queue = TickQueue::default();
        assert!(queue.schedule((1, 64, 1), "minecraft:sand".into(), 10, 0));
        assert!(queue.schedule((2, 64, 1), "minecraft:sand".into(), 10, 0));
        assert!(queue.schedule((3, 64, 1), "minecraft:sand".into(), 10, -1));
        assert!(queue.schedule((4, 64, 1), "minecraft:sand".into(), 10, 2));
        assert!(queue.schedule((5, 64, 1), "minecraft:sand".into(), 9, 3));
        assert!(queue.schedule((6, 64, 1), "minecraft:sand".into(), 11, -3));

        let due = queue.drain_due(10, 100, |_| true);
        let xs: Vec<i32> = due.iter().map(|t| t.pos.0).collect();
        assert_eq!(xs, vec![5, 3, 1, 2, 4]);
        assert_eq!(queue.len(), 1);
        let next = queue.drain_due(11, 100, |_| true);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].pos.0, 6);
        assert!(queue.is_empty());
    }

    #[test]
    fn deduplicates_same_position_and_target_keeping_earlier_schedule() {
        let mut queue = TickQueue::default();
        assert!(queue.schedule((2, 5, 2), "minecraft:water".into(), 7, 0));
        // Re-scheduling the same (pos, target) for a later tick is ignored,
        // matching the official 26.3 server measurement.
        assert!(!queue.schedule((2, 5, 2), "minecraft:water".into(), 12, -1));
        // A different target at the same position is allowed.
        assert!(queue.schedule((2, 5, 2), "minecraft:flowing_water".into(), 9, 0));
        assert_eq!(queue.len(), 2);

        let at_7 = queue.drain_due(7, 100, |_| true);
        assert_eq!(at_7.len(), 1);
        assert_eq!(at_7[0].target, "minecraft:water");
        // After draining, the same (pos, target) can be scheduled again.
        assert!(queue.schedule((2, 5, 2), "minecraft:water".into(), 12, 0));
        assert!(queue.has_scheduled((2, 5, 2), "minecraft:water"));
    }

    #[test]
    fn respects_per_tick_limit_and_defers_remainder_to_next_tick() {
        let mut queue = TickQueue::default();
        for x in 0..10 {
            queue.schedule((x, 64, 0), "minecraft:water".into(), 5, 0);
        }
        let first = queue.drain_due(5, 4, |_| true);
        assert_eq!(
            first.iter().map(|t| t.pos.0).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert_eq!(queue.len(), 6);
        let second = queue.drain_due(6, 4, |_| true);
        assert_eq!(
            second.iter().map(|t| t.pos.0).collect::<Vec<_>>(),
            vec![4, 5, 6, 7]
        );
        let third = queue.drain_due(7, 4, |_| true);
        assert_eq!(
            third.iter().map(|t| t.pos.0).collect::<Vec<_>>(),
            vec![8, 9]
        );
        assert!(queue.is_empty());
    }

    #[test]
    fn skips_unloaded_chunks_and_removes_on_unload() {
        let mut queue = TickQueue::default();
        queue.schedule((2, 64, 2), "minecraft:water".into(), 5, 0);
        queue.schedule((20, 64, 2), "minecraft:water".into(), 5, 0);
        queue.schedule((-3, 64, -5), "minecraft:lava".into(), 30, 0);

        assert!(queue.remove_chunk((-1, -1)));
        assert_eq!(queue.len(), 2);

        // Chunk (1, 0) is unloaded at drain time; only chunk (0, 0) runs.
        let due = queue.drain_due(5, 100, |chunk| chunk == (0, 0));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].pos, (2, 64, 2));
        assert!(queue.is_empty());
    }

    #[test]
    fn chunk_snapshot_and_reload_preserve_relative_delay_and_order() {
        let mut queue = TickQueue::default();
        // Measured official 26.3 delays: sand=2, dragon_egg=5, water=5, lava=30.
        queue.schedule((6, 10, 6), "minecraft:sand".into(), 8, 0);
        queue.schedule((14, 10, 14), "minecraft:dragon_egg".into(), 11, 0);
        queue.schedule((2, 10, 2), "minecraft:water".into(), 11, -1);

        let saved = queue.snapshot_chunk((0, 0), 6);
        assert_eq!(
            saved,
            vec![
                SavedTick {
                    target: "minecraft:sand".into(),
                    x: 6,
                    y: 10,
                    z: 6,
                    delay: 2,
                    priority: 0,
                },
                SavedTick {
                    target: "minecraft:water".into(),
                    x: 2,
                    y: 10,
                    z: 2,
                    delay: 5,
                    priority: -1,
                },
                SavedTick {
                    target: "minecraft:dragon_egg".into(),
                    x: 14,
                    y: 10,
                    z: 14,
                    delay: 5,
                    priority: 0,
                },
            ]
        );

        let mut reloaded = TickQueue::default();
        reloaded.load_chunk((0, 0), &saved, 100);
        assert_eq!(reloaded.drain_due(101, 100, |_| true).len(), 0);
        let at_102 = reloaded.drain_due(102, 100, |_| true);
        assert_eq!(at_102.len(), 1);
        assert_eq!(at_102[0].target, "minecraft:sand");
        let at_105 = reloaded.drain_due(105, 100, |_| true);
        assert_eq!(
            at_105.iter().map(|t| t.target.as_str()).collect::<Vec<_>>(),
            vec!["minecraft:water", "minecraft:dragon_egg"]
        );
    }

    #[test]
    fn classifies_fluid_and_falling_block_states_with_measured_delays() {
        assert_eq!(
            fluid_tick_for_state("minecraft:water"),
            Some(("minecraft:water", 5))
        );
        assert_eq!(
            fluid_tick_for_state("minecraft:water[level=0]"),
            Some(("minecraft:water", 5))
        );
        assert_eq!(
            fluid_tick_for_state("minecraft:water[level=1]"),
            Some(("minecraft:flowing_water", 5))
        );
        assert_eq!(
            fluid_tick_for_state("minecraft:oak_slab[type=bottom,waterlogged=true]"),
            Some(("minecraft:water", 5))
        );
        assert_eq!(
            fluid_tick_for_state("minecraft:oak_slab[type=bottom,waterlogged=false]"),
            None
        );
        assert_eq!(
            fluid_tick_for_state("minecraft:lava[level=0]"),
            Some(("minecraft:lava", 30))
        );
        assert_eq!(
            fluid_tick_for_state("minecraft:lava[level=2]"),
            Some(("minecraft:flowing_lava", 30))
        );
        assert_eq!(
            block_tick_for_state("minecraft:sand"),
            Some(("minecraft:sand", 2))
        );
        assert_eq!(
            block_tick_for_state("minecraft:red_sand"),
            Some(("minecraft:red_sand", 2))
        );
        assert_eq!(
            block_tick_for_state("minecraft:gravel"),
            Some(("minecraft:gravel", 2))
        );
        assert_eq!(
            block_tick_for_state("minecraft:red_concrete_powder"),
            Some(("minecraft:red_concrete_powder", 2))
        );
        assert_eq!(
            block_tick_for_state("minecraft:anvil[facing=north]"),
            Some(("minecraft:anvil", 2))
        );
        assert_eq!(
            block_tick_for_state("minecraft:dragon_egg"),
            Some(("minecraft:dragon_egg", 5))
        );
        assert_eq!(block_tick_for_state("minecraft:stone"), None);
    }
}
