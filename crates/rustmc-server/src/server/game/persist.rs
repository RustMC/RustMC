//! The game loop's persistence: recovering journaled edits at startup,
//! autosaves, saving on shutdown and per-player state.
//!
//! Why: players must find their world and themselves as they left them,
//! even after a crash.
//! Done: startup replay of the journal onto saved or generated columns,
//! followed by a save; saving changed columns, every player and the level;
//! one journal write per tick with the blocks, containers and players that
//! changed in it, where whatever a player holds in a window counts as put
//! back; after a complete save the journal keeps only the edits of damaged
//! columns, which are never saved.
//! TODO: saving off the game thread (a save of many changed columns pauses the
//! tick it runs in).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::windows::{OpenKind, OpenWindow};
use super::{Game, Player};
use crate::chunk_adapter::{OVERWORLD_MIN_Y, StateKind};
use crate::item::ItemStack;
use crate::net::identity::{GameProfile, uuid_text};
use crate::server::connection::ConnectionId;
use crate::server::connection::Event;
use crate::server::log;
use crate::server::world::column::MAX_Y;
use crate::server::world::view::chunk_of_block;
use crate::storage::containers::container_tag;
use crate::storage::furnaces::furnace_tag;
use crate::storage::journal::{Edit, Subject};
use crate::storage::players::{PlayerData, player_file};
use crate::storage::world_files::{BlockEntitySaveView, LevelData, StorageError};
use crate::world::inventory::PlayerInventory;

/// A block position.
type BlockPos = (i32, i32, i32);

/// What changed this tick and goes into the journal at its end; blocks are
/// there already.
#[derive(Debug, Default)]
pub(super) struct JournalWork {
    containers: BTreeSet<BlockPos>,
    furnaces: BTreeSet<BlockPos>,
    signs: BTreeSet<BlockPos>,
    players: BTreeSet<ConnectionId>,
    /// A record is missing from the journal and no save made up for it yet.
    unsaved_problem: bool,
    /// Tick of the last save forced by the journal.
    forced_save: Option<u64>,
}

/// Ticks between two saves forced by a failing or full journal, so that a
/// journal that cannot take a record does not save the world every tick.
const FORCED_SAVE_INTERVAL_TICKS: u64 = 100;
/// Journal size at which it is compacted to the newest records.
const COMPACT_JOURNAL_BYTES: u64 = 16 * 1024 * 1024;
/// Size after compaction from which the world is saved, so that the journal
/// can start over: compacting soon again would not help.
const FULL_JOURNAL_BYTES: u64 = COMPACT_JOURNAL_BYTES / 2;

/// The items of a player as the journal or their file has them.
#[derive(Debug)]
pub(super) struct Recorded {
    /// Revision of the inventory at that time; none when it was replaced.
    revision: Option<u64>,
    /// What was in an open window or on the cursor then.
    held: Vec<ItemStack>,
    /// The inventory with that put back.
    slots: Vec<Option<ItemStack>>,
}

impl Recorded {
    pub fn of(inventory: &PlayerInventory) -> Self {
        Self {
            revision: Some(inventory.revision()),
            held: Vec::new(),
            slots: inventory.slots().to_vec(),
        }
    }

    /// Compares every slot next time, after the whole inventory was replaced.
    pub fn forget_revision(&mut self) {
        self.revision = None;
    }
}

impl Player {
    /// Stacks that are in no inventory slot: the cursor and crafting grids.
    fn held_stacks(&self) -> impl Iterator<Item = &ItemStack> {
        let table = match &self.open_window {
            Some(OpenWindow {
                kind: OpenKind::CraftingTable(table),
                ..
            }) => table.grid.as_slice(),
            _ => &[],
        };
        let held = &self.held;
        held.cursor
            .iter()
            .chain(held.grid.iter().chain(table).flatten())
    }

    /// The inventory as it would be if every window were closed now.
    /// TODO: a stack that finds no room would be thrown then; here it is
    /// left out, so a crash still loses it. It could be recorded as an item
    /// on the ground.
    fn inventory_to_save(&self) -> PlayerInventory {
        let mut inventory = self.inventory.clone();
        for stack in self.held_stacks() {
            let _ = inventory.return_item(stack.clone());
        }
        inventory
    }

    /// Whether the items differ from those recorded last, which are brought
    /// up to date.
    fn items_changed(&mut self) -> bool {
        let same = self.recorded.revision == Some(self.inventory.revision())
            && self.held_stacks().eq(&self.recorded.held);
        if same {
            return false;
        }
        let slots = self.inventory_to_save().slots().to_vec();
        let changed = slots != self.recorded.slots;
        self.recorded = Recorded {
            revision: Some(self.inventory.revision()),
            held: self.held_stacks().cloned().collect(),
            slots,
        };
        changed
    }
}

/// The entries of `blocks` that lie in a chunk.
fn in_chunk<T>(
    blocks: &BTreeMap<BlockPos, T>,
    chunk: (i32, i32),
) -> impl Iterator<Item = (&BlockPos, &T)> {
    let west = chunk.0 * 16;
    blocks
        .range((west, i32::MIN, i32::MIN)..(west + 16, i32::MIN, i32::MIN))
        .filter(move |(pos, _)| chunk_of_block(**pos) == chunk)
}

impl Game {
    /// Applies edits recovered from the journal, then saves them so the
    /// journal can start empty. Events that are not columns are put aside and
    /// handled once the world is whole.
    pub fn recover(
        &mut self,
        edits: &[Edit],
        events: &Receiver<Event>,
    ) -> Result<(), StorageError> {
        let mut later = Vec::new();
        let changed: BTreeSet<(i32, i32)> = edits.iter().flat_map(Edit::chunks).collect();
        self.load(changed, events, &mut later);
        for edit in edits {
            if let Edit::Block(edit) = edit {
                self.store.set_block(edit.x, edit.y, edit.z, edit.state);
            }
        }
        for edit in edits {
            if let Edit::Block(edit) = edit {
                self.forget_lost_sign((edit.x, edit.y, edit.z));
            }
        }
        self.replay_container_edits(edits)?;
        if !edits.is_empty() {
            log::event("journal_recovered", &[("edits", &edits.len())]);
            self.save_all();
        }
        if let Some(chunk) = self.store.spawn_chunk() {
            self.load([chunk], events, &mut later);
            self.spawn = self.ground_in(chunk);
        }
        for event in later {
            self.handle(event);
        }
        Ok(())
    }

    /// Waits until the workers delivered these columns.
    fn load(
        &mut self,
        positions: impl IntoIterator<Item = (i32, i32)>,
        events: &Receiver<Event>,
        later: &mut Vec<Event>,
    ) {
        for position in positions {
            while self.store.column(position).is_none() {
                self.store.request(position);
                match events.recv() {
                    Ok(event @ Event::ChunkReady(_)) => self.handle(event),
                    Ok(event) => later.push(event),
                    Err(_) => return,
                }
            }
        }
    }

    /// A place to stand under open sky in a loaded chunk: on grass if there is
    /// any, else on solid ground, else on the water, and as near to the middle
    /// of the chunk as possible.
    fn ground_in(&self, (cx, cz): (i32, i32)) -> [f64; 3] {
        let Some(column) = self.store.column((cx, cz)) else {
            return self.spawn;
        };
        let tables = &self.source.tables;
        let mut best: Option<((u8, i32), [f64; 3])> = None;
        for (x, z) in (0..16).flat_map(|z| (0..16).map(move |x| (x, z))) {
            let top = (OVERWORLD_MIN_Y..MAX_Y).rev().find(|y| {
                column
                    .get(x as usize, *y, z as usize)
                    .is_some_and(|state| tables.kind(state) != Some(StateKind::Air))
            });
            let Some(y) = top else { continue };
            let Some(state) = column.get(x as usize, y, z as usize) else {
                continue;
            };
            let grass = tables
                .state_name(state)
                .is_some_and(|name| name.starts_with("minecraft:grass_block"));
            let ground = match tables.kind(state) {
                _ if grass => 0,
                Some(StateKind::Fluid) => 2,
                _ => 1,
            };
            let order = (ground, (x - 8) * (x - 8) + (z - 8) * (z - 8));
            if best.is_none_or(|(first, _)| order < first) {
                let place = |chunk: i32, local: i32| f64::from(chunk * 16 + local) + 0.5;
                best = Some((order, [place(cx, x), f64::from(y + 1), place(cz, z)]));
            }
        }
        best.map_or(self.spawn, |(_, position)| position)
    }

    /// Notes that a chest or barrel changed this tick, and the player who
    /// changed it, if one did.
    pub(super) fn note_container_change(&mut self, pos: BlockPos, actor: Option<ConnectionId>) {
        self.store.mark_dirty(pos.0, pos.2);
        self.journal_work.containers.insert(pos);
        self.journal_work.players.extend(actor);
    }

    /// Notes that a player changed a furnace this tick, or that it was broken.
    pub(super) fn note_furnace_change(&mut self, pos: BlockPos, actor: Option<ConnectionId>) {
        self.store.mark_dirty(pos.0, pos.2);
        self.journal_work.furnaces.insert(pos);
        self.journal_work.players.extend(actor);
    }

    /// Notes that what is written on a sign changed this tick.
    pub(super) fn note_sign_change(&mut self, pos: BlockPos) {
        self.journal_work.signs.insert(pos);
    }

    /// Adds this tick's container changes and the files of players whose
    /// items changed to the journal and makes the tick durable.
    fn flush_journal(&mut self) -> Result<(), String> {
        if self.journal.is_stalled() {
            // First the tick that could not be written.
            self.journal.sync().map_err(|error| error.to_string())?;
        }
        for (&id, player) in &mut self.players {
            if player.items_changed() {
                self.journal_work.players.insert(id);
            }
        }
        let work = &self.journal_work;
        let mut edits = Vec::new();
        for &pos in &work.containers {
            edits.push(match self.containers.blocks.get(&pos) {
                Some(data) => Edit::Set {
                    pos,
                    tag: container_tag(pos, data),
                },
                None => Edit::Remove { pos },
            });
        }
        for &pos in &work.furnaces {
            edits.push(match self.furnaces.blocks.get(&pos) {
                Some(data) => Edit::Set {
                    pos,
                    tag: furnace_tag(pos, data),
                },
                None => Edit::Remove { pos },
            });
        }
        // A sign that was broken needs no record: its text is not used without
        // the block.
        for &pos in &work.signs {
            if let Some(sign) = self.store.sign(pos) {
                let tag = sign.tag(pos);
                edits.push(Edit::Set { pos, tag });
            }
        }
        for id in &work.players {
            let Some(player) = self.players.get(id) else {
                continue;
            };
            let uuid = player.profile.uuid;
            let tag = player_file(&self.player_data(player));
            edits.push(Edit::Player { uuid, tag });
        }
        edits.extend(self.take_entity_edits());
        // A record that is refused does not hold up the others; the caller
        // then saves the world.
        let mut problem = None;
        for edit in &edits {
            if let Err(error) = self.journal.append(edit) {
                problem = Some(error.to_string());
            }
        }
        self.journal_work.containers.clear();
        self.journal_work.furnaces.clear();
        self.journal_work.signs.clear();
        self.journal_work.players.clear();
        // The journal keeps a tick that it cannot write and tries again.
        self.journal.sync().map_err(|error| error.to_string())?;
        problem.map_or(Ok(()), Err)
    }

    /// Journals the current file of player `id` before it is written, so
    /// that no older record of that player can be replayed over it.
    pub(super) fn journal_player(&mut self, id: ConnectionId) {
        self.journal_work.players.insert(id);
        if let Err(error) = self.flush_journal() {
            log::event("journal_sync_failed", &[("error", &error)]);
            self.journal_work.unsaved_problem = true;
        }
    }

    /// Makes this tick's changes durable. When the journal fails or stays
    /// large after compaction, the world is saved, at most once per
    /// [`FORCED_SAVE_INTERVAL_TICKS`].
    pub(super) fn sync_journal(&mut self) {
        let mut result = self.flush_journal();
        if std::mem::take(&mut self.journal_work.unsaved_problem) && result.is_ok() {
            result = Err("an earlier record could not be written".to_owned());
        }
        if result.is_ok() && self.journal.len() > COMPACT_JOURNAL_BYTES {
            result = match self.journal.retain(|_| true) {
                Ok(()) if self.journal.len() > FULL_JOURNAL_BYTES => {
                    Err("the journal is full".to_owned())
                }
                compacted => compacted.map_err(|error| error.to_string()),
            };
        }
        let Err(problem) = result else {
            return;
        };
        let due = self
            .journal_work
            .forced_save
            .is_none_or(|last| self.tick.saturating_sub(last) >= FORCED_SAVE_INTERVAL_TICKS);
        if due {
            log::event(
                "journal_sync_failed",
                &[("error", &problem), ("effect", &"saving now")],
            );
            self.journal_work.forced_save = Some(self.tick);
            self.save_all();
        } else {
            self.journal_work.unsaved_problem = true;
        }
    }

    /// Starts the journal over after a save. Edits of damaged columns stay,
    /// because those columns are never saved.
    fn empty_journal(&mut self) -> bool {
        let store = &self.store;
        let unsaved_entities = self.entities_not_in_files();
        let emptied = self.journal.retain(|subject| match subject {
            Subject::Block(pos) => store.is_journal_only(chunk_of_block(pos)),
            Subject::Entity(uuid) => unsaved_entities.contains(&uuid),
            // A sign in a damaged chunk is in no file, like the blocks there.
            Subject::Container(pos) => {
                store.is_journal_only(chunk_of_block(pos)) && store.sign(pos).is_some()
            }
            Subject::Player(_) => false,
        });
        if let Err(error) = &emptied {
            log::event("journal_reset_failed", &[("error", error)]);
        }
        emptied.is_ok()
    }

    /// Saves changed columns, every player and the level; empties the
    /// journal only when all of it succeeded.
    pub(super) fn save_all(&mut self) {
        let started = Instant::now();
        // Everything pending is journaled first, player files included, so
        // that if this save is not complete no older journaled copy of a
        // player is replayed over the file written below.
        let online: Vec<ConnectionId> = self.players.keys().copied().collect();
        self.journal_work.players.extend(online);
        let journaled = self.flush_journal();
        if let Err(error) = &journaled {
            log::event("save_failed", &[("what", &"journal"), ("error", error)]);
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as u32);
        self.sync_chunk_ticks_for_save();
        let dirty: Vec<(i32, i32)> = self.store.dirty_columns().map(|c| (c.x, c.z)).collect();
        let columns = self.source.files.save_columns_with_block_entities(
            self.store.dirty_columns(),
            &self.source.tables,
            self.tick,
            timestamp,
            Some(BlockEntitySaveView {
                containers: &self.containers.blocks,
                container_chunks: &self.containers.loaded_chunks,
                furnaces: &self.furnaces.blocks,
                furnace_chunks: &self.furnaces.loaded_chunks,
            }),
        );
        let mut complete = match columns {
            Ok(_) => {
                self.store.mark_saved(&dirty, |chunk| {
                    let containers = in_chunk(&self.containers.blocks, chunk);
                    let furnaces = in_chunk(&self.furnaces.blocks, chunk);
                    containers
                        .map(|(pos, data)| container_tag(*pos, data))
                        .chain(furnaces.map(|(pos, data)| furnace_tag(*pos, data)))
                        .collect()
                });
                true
            }
            Err(error) => {
                log::event("save_failed", &[("what", &"chunks"), ("error", &error)]);
                false
            }
        };
        complete &= self.save_entity_files(timestamp);
        if complete && journaled.is_err() {
            // Every block, container and entity is in its chunk now; the journal's
            // old player records must not outlive the files written next.
            complete = self.empty_journal();
        }
        for player in self.players.values() {
            complete &= self.save_player(player);
        }
        let level = LevelData {
            seed: self.seed,
            world_age: self.tick,
            day_time: self.day_time,
        };
        if let Err(error) = self.source.files.save_level(&level) {
            log::event("save_failed", &[("what", &"level"), ("error", &error)]);
            complete = false;
        }
        if complete {
            self.empty_journal();
        }
        log::event(
            "world_saved",
            &[
                ("chunks", &dirty.len()),
                ("players", &self.players.len()),
                ("complete", &complete),
                ("ms", &started.elapsed().as_millis()),
            ],
        );
    }

    /// The state of `player` as it is saved.
    pub(super) fn player_data(&self, player: &Player) -> PlayerData {
        PlayerData {
            position: player.position,
            yaw: player.yaw,
            pitch: player.pitch,
            game_mode: player.game_mode,
            flying: player.flying,
            fall_distance: player.health.fall_distance(player.position[1]),
            health: player.health.health.max(0.0),
            food: player.health.food,
            saturation: player.health.saturation,
            exhaustion: player.health.exhaustion,
            food_tick_timer: player.health.food_tick_timer,
            air: player.health.air,
            fire: player.health.fire,
            xp_level: player.xp.level,
            xp_progress: player.xp.progress,
            xp_total: player.xp.total,
            inventory: player.inventory_to_save(),
            kept: player.kept.clone(),
            other: Arc::clone(&player.other_tags),
        }
    }

    /// Saves one player's state; `false` when it could not be written.
    pub(super) fn save_player(&self, player: &Player) -> bool {
        let data = self.player_data(player);
        match self.source.files.save_player(&player.profile.uuid, &data) {
            Ok(()) => true,
            Err(error) => {
                log::event(
                    "save_failed",
                    &[
                        ("what", &"player"),
                        ("name", &player.profile.name),
                        ("error", &error),
                    ],
                );
                false
            }
        }
    }

    /// A returning player's saved state. A damaged file is logged and the
    /// player starts at spawn; the file is replaced at their next save.
    pub(super) fn load_player(&self, profile: &GameProfile) -> Option<PlayerData> {
        match self
            .source
            .files
            .load_player(&profile.uuid, |item| self.items.max_stack(item))
        {
            Ok(saved) => saved,
            Err(error) => {
                log::event(
                    "player_load_failed",
                    &[("uuid", &uuid_text(&profile.uuid)), ("error", &error)],
                );
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_blocks_of_the_chunk_are_picked() {
        let inside = [(-16, -64, 32), (-1, 319, 47)];
        let outside = [(-17, 0, 40), (0, 0, 40), (-8, 0, 31), (-8, 0, 48)];
        let blocks = inside.iter().chain(&outside).map(|pos| (*pos, ()));
        let blocks: BTreeMap<BlockPos, ()> = blocks.collect();
        let picked: Vec<BlockPos> = in_chunk(&blocks, (-1, 2)).map(|(pos, ())| *pos).collect();
        assert_eq!(picked, inside);
    }
}
