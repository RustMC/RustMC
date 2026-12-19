//! The game loop's persistence: recovering journaled edits at startup,
//! autosaves, saving on shutdown and per-player state.
//!
//! Why: players must find their world and themselves as they left them,
//! even after a crash.
//! Done: startup replay of the journal onto saved or generated columns,
//! followed by a save; saving changed columns, every player and the level;
//! the journal is emptied only after a save fully succeeded and while no
//! damaged column holds edits only it records; per-tick journal sync. Not done: saving off the game thread (a save of many changed
//! columns pauses the tick it runs in).

use std::collections::BTreeSet;
use std::sync::mpsc::Receiver;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::{Game, Player};
use crate::chunk_adapter::{OVERWORLD_MIN_Y, StateKind};
use crate::net::identity::{GameProfile, uuid_text};
use crate::server::connection::ConnectionId;
use crate::server::connection::Event;
use crate::server::log;
use crate::server::world::column::MAX_Y;
use crate::server::world::view::chunk_of_block;
use crate::storage::container_journal::ContainerEdit;
use crate::storage::containers::container_tag;
use crate::storage::furnaces::furnace_tag;

/// A block position.
type BlockPos = (i32, i32, i32);

/// What changed this tick and goes into the container journal at its end.
#[derive(Debug, Default)]
pub(super) struct JournalWork {
    containers: BTreeSet<BlockPos>,
    furnaces: BTreeSet<BlockPos>,
    players: BTreeSet<ConnectionId>,
    /// Tick of the last save forced by the journal.
    forced_save: Option<u64>,
}

/// Ticks between two saves forced by a failing or full journal, so that a
/// journal that cannot take a record does not save the world every tick.
const FORCED_SAVE_INTERVAL_TICKS: u64 = 100;
/// Journal size at which the world is saved so the journal can start over;
/// bounds disk use between autosaves.
const MAX_CONTAINER_JOURNAL_BYTES: u64 = 64 * 1024 * 1024;
use crate::storage::journal::BlockEdit;
use crate::storage::players::PlayerData;
use crate::storage::world_files::{BlockEntitySaveView, LevelData, StorageError};

impl Game {
    /// Applies edits recovered from the journal, then saves them so the
    /// journal can start empty. Events that are not columns are put aside and
    /// handled once the world is whole.
    pub fn recover(
        &mut self,
        edits: &[BlockEdit],
        container_edits: &[ContainerEdit],
        events: &Receiver<Event>,
    ) -> Result<(), StorageError> {
        let mut later = Vec::new();
        let mut changed: BTreeSet<(i32, i32)> = edits
            .iter()
            .map(|edit| chunk_of_block((edit.x, edit.y, edit.z)))
            .collect();
        for pos in container_edits.iter().filter_map(ContainerEdit::pos) {
            changed.insert(chunk_of_block(pos));
        }
        self.load(changed.iter().copied(), events, &mut later);
        for edit in edits {
            self.store.set_block(edit.x, edit.y, edit.z, edit.state);
        }
        self.replay_container_edits(container_edits)?;
        if !edits.is_empty() || !container_edits.is_empty() {
            log::event(
                "journal_recovered",
                &[
                    ("edits", &edits.len()),
                    ("container_edits", &container_edits.len()),
                ],
            );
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

    /// Writes this tick's container changes and the files of the players who
    /// made them, once each.
    fn write_container_journal(&mut self) -> Result<(), String> {
        let work = &self.journal_work;
        if work.containers.is_empty() && work.furnaces.is_empty() && work.players.is_empty() {
            return Ok(());
        }
        // The work is cleared only once its records are committed; until
        // then a forced save still covers it.
        let mut edits = Vec::new();
        for &pos in &work.containers {
            edits.push(match self.containers.blocks.get(&pos) {
                Some(data) => ContainerEdit::Set {
                    pos,
                    tag: container_tag(pos, data),
                },
                None => ContainerEdit::Remove { pos },
            });
        }
        for &pos in &work.furnaces {
            edits.push(match self.furnaces.blocks.get(&pos) {
                Some(data) => ContainerEdit::Set {
                    pos,
                    tag: furnace_tag(pos, data),
                },
                None => ContainerEdit::Remove { pos },
            });
        }
        for id in &work.players {
            let Some(player) = self.players.get(id) else {
                continue;
            };
            let tag = self
                .source
                .files
                .player_file(&player.profile.uuid, &self.player_data(player))
                .map_err(|error| error.to_string())?;
            edits.push(ContainerEdit::Player {
                uuid: player.profile.uuid,
                tag,
            });
        }
        for edit in &edits {
            self.container_journal
                .append(edit)
                .map_err(|error| error.to_string())?;
        }
        self.container_journal
            .commit()
            .map_err(|error| error.to_string())?;
        self.journal_work.containers.clear();
        self.journal_work.furnaces.clear();
        self.journal_work.players.clear();
        Ok(())
    }

    /// Writes this tick's container records and makes them durable.
    fn flush_container_journal(&mut self) -> Result<(), String> {
        self.write_container_journal()?;
        self.container_journal
            .sync()
            .map_err(|error| error.to_string())
    }

    /// Journals the current file of player `id` before it is written, so
    /// that no older record of that player can be replayed over it.
    pub(super) fn journal_player(&mut self, id: ConnectionId) {
        self.journal_work.players.insert(id);
        if let Err(error) = self.flush_container_journal() {
            log::event("container_journal_sync_failed", &[("error", &error)]);
        }
    }

    /// Makes this tick's journaled edits durable. Containers and players go
    /// first, then blocks. A tick's container and player records are kept or
    /// dropped together. When a journal fails, or grows too large, the world
    /// is saved, at most once per [`FORCED_SAVE_INTERVAL_TICKS`].
    pub(super) fn sync_journal(&mut self) {
        let containers = self.flush_container_journal();
        let blocks = self.journal.sync().map_err(|error| error.to_string());
        let problem = match containers.and(blocks) {
            Err(error) => Some(error),
            Ok(()) if self.container_journal.len() > MAX_CONTAINER_JOURNAL_BYTES => {
                Some("container journal is full".to_owned())
            }
            Ok(()) => None,
        };
        let Some(problem) = problem else {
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
        }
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
        let journaled = self.flush_container_journal();
        if let Err(error) = &journaled {
            log::event(
                "save_failed",
                &[("what", &"container journal"), ("error", error)],
            );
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
                self.store.mark_saved(&dirty);
                true
            }
            Err(error) => {
                log::event("save_failed", &[("what", &"chunks"), ("error", &error)]);
                false
            }
        };
        if complete && journaled.is_err() {
            // Every container is in its chunk now; the journal's old player
            // records must not outlive the files written next, and a stalled
            // journal starts over.
            if let Err(error) = self.container_journal.reset() {
                log::event("container_journal_reset_failed", &[("error", &error)]);
                complete = false;
            }
        }
        for player in self.players.values() {
            complete &= self.save_player(player);
        }
        complete &= self.save_animals();
        let level = LevelData {
            seed: self.seed,
            world_age: self.tick,
            day_time: self.day_time,
        };
        if let Err(error) = self.source.files.save_level(&level) {
            log::event("save_failed", &[("what", &"level"), ("error", &error)]);
            complete = false;
        }
        // Block edits on damaged columns exist only in the block journal;
        // containers are always in their chunks after a complete save.
        if complete
            && !self.store.has_journal_only_edits()
            && let Err(error) = self.journal.reset()
        {
            log::event("journal_reset_failed", &[("error", &error)]);
        }
        if complete && let Err(error) = self.container_journal.reset() {
            log::event("container_journal_reset_failed", &[("error", &error)]);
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
            xp_level: player.xp.level,
            xp_progress: player.xp.progress,
            xp_total: player.xp.total,
            inventory: player.inventory.clone(),
            kept: player.kept.clone(),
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
