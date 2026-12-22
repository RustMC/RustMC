//! Items on the ground across restarts and crashes.
//!
//! Why: what a player dropped or lost by dying has to be there when they come
//! back for it.
//! Done: a chunk's items come with the chunk and leave with it; a save writes
//! them into the entity files; an item that appears, changes, comes to rest,
//! crosses into another chunk or vanishes goes into the tick's journal.
//! TODO: the same for experience orbs (#240).
//!
//! Sources: `storage/entities.rs` for the format.

use std::collections::{BTreeMap, BTreeSet};

use super::{Dropped, RESTING_SPEED};
use crate::server::game::Game;
use crate::server::log;
use crate::server::world::view::chunk_of;
use crate::storage::entities::GroundItem;
use crate::storage::journal::Edit;
use crate::storage::nbt::Tag;

type ChunkPos = (i32, i32);

/// What differs from what is on the disk.
#[derive(Debug, Default)]
pub(in crate::server::game) struct ItemWork {
    /// Items that changed since the journal was last written.
    changed: BTreeSet<i32>,
    /// Records of those that vanished since then.
    gone: Vec<Edit>,
    /// Chunks whose items changed or grew older since the entity files were
    /// written.
    unsaved: BTreeSet<ChunkPos>,
}

impl ItemWork {
    /// Notes that an item appeared or changed in `chunk`.
    pub(super) fn note(&mut self, entity_id: i32, chunk: ChunkPos) {
        self.changed.insert(entity_id);
        self.unsaved.insert(chunk);
    }

    /// Notes that the items of `chunk` grew older, which needs no record.
    pub(super) fn note_age(&mut self, chunk: ChunkPos) {
        self.unsaved.insert(chunk);
    }

    /// Notes that `item` was taken out of the world.
    pub(super) fn note_gone(&mut self, item: &Dropped) {
        self.changed.remove(&item.entity_id);
        self.gone.push(item.edit(None));
        self.unsaved.insert(item.chunk());
    }

    /// Whether the chunk has to stay loaded until the next save.
    pub(in crate::server::game) fn is_unsaved(&self, chunk: ChunkPos) -> bool {
        self.unsaved.contains(&chunk)
    }
}

impl Dropped {
    fn from_saved(entity_id: i32, item: GroundItem, saved_in: Option<ChunkPos>) -> Self {
        let still = |axis: usize| item.velocity[axis].abs() < RESTING_SPEED;
        Self {
            entity_id,
            resting: item.on_ground && still(0) && still(2),
            item,
            moved: false,
            saved_in,
        }
    }

    pub(super) fn chunk(&self) -> ChunkPos {
        chunk_of(self.item.position[0], self.item.position[2])
    }

    fn tag(&self) -> Tag {
        let mut item = self.item.clone();
        item.on_ground = self.resting;
        item.tag()
    }

    fn edit(&self, tag: Option<Tag>) -> Edit {
        Edit::Item {
            uuid: self.item.uuid,
            chunk: self.chunk(),
            saved_in: self.saved_in,
            tag,
        }
    }
}

impl Game {
    /// Puts the items among the saved `entities` of a chunk into the world.
    pub(in crate::server::game) fn add_saved_items(&mut self, chunk: ChunkPos, entities: &[Tag]) {
        for tag in entities {
            self.add_saved_item(chunk, tag, Some(chunk));
        }
    }

    fn add_saved_item(&mut self, chunk: ChunkPos, tag: &Tag, saved_in: Option<ChunkPos>) {
        let read = GroundItem::read(tag, chunk, |item| self.items.max_stack(item));
        let Some(item) = read else {
            return;
        };
        // An item that crossed into this chunk before it was loaded.
        if self
            .drops
            .values()
            .any(|known| known.item.uuid == item.uuid)
        {
            return;
        }
        let entity_id = self.take_entity_id();
        let item = Dropped::from_saved(entity_id, item, saved_in);
        self.drops.insert(entity_id, item);
    }

    /// Brings one item to the state of a journal record.
    pub(in crate::server::game) fn replay_item(
        &mut self,
        uuid: &[u8; 16],
        chunk: ChunkPos,
        saved_in: Option<ChunkPos>,
        tag: Option<&Tag>,
    ) {
        self.drops.retain(|_, known| known.item.uuid != *uuid);
        if let Some(tag) = tag {
            self.add_saved_item(chunk, tag, saved_in);
        }
        self.item_work.unsaved.insert(chunk);
        self.item_work.unsaved.extend(saved_in);
    }

    /// Takes the items of unloaded chunks out of the world; they are saved.
    pub(in crate::server::game) fn forget_items(&mut self, gone: impl Fn(ChunkPos) -> bool) {
        self.drops.retain(|_, item| !gone(item.chunk()));
    }

    /// Journal records of the items that changed this tick.
    pub(in crate::server::game) fn take_item_edits(&mut self) -> Vec<Edit> {
        let mut edits = std::mem::take(&mut self.item_work.gone);
        for id in std::mem::take(&mut self.item_work.changed) {
            if let Some(item) = self.drops.get(&id) {
                edits.push(item.edit(Some(item.tag())));
            }
        }
        edits
    }

    /// Items a save had to leave out, because the chunk they were dropped in
    /// is still being loaded. Only the journal has them.
    pub(in crate::server::game) fn items_not_in_files(&self) -> BTreeSet<[u8; 16]> {
        self.drops
            .values()
            .filter(|item| self.item_work.is_unsaved(item.chunk()))
            .map(|item| item.item.uuid)
            .collect()
    }

    /// Writes the items that are not in the entity files yet; `false` if
    /// that failed.
    pub(in crate::server::game) fn save_items(&mut self, timestamp: u32) -> bool {
        // What a chunk that is still being loaded has in its file is not
        // known yet, so it waits.
        let mut items: BTreeMap<ChunkPos, Vec<Tag>> = self
            .item_work
            .unsaved
            .iter()
            .filter(|chunk| self.store.is_loaded(**chunk))
            .map(|chunk| (*chunk, Vec::new()))
            .collect();
        for item in self.drops.values() {
            if let Some(items) = items.get_mut(&item.chunk()) {
                items.push(item.tag());
            }
        }
        let written: BTreeSet<ChunkPos> = items.keys().copied().collect();
        let is_readable = |tag: &Tag, chunk| {
            GroundItem::read(tag, chunk, |item| self.items.max_stack(item)).is_some()
        };
        let files = &self.source.files;
        if let Err(error) = files.save_ground_items(items, is_readable, timestamp) {
            log::event("save_failed", &[("what", &"items"), ("error", &error)]);
            return false;
        }
        for item in self.drops.values_mut() {
            let chunk = item.chunk();
            if written.contains(&chunk) {
                item.saved_in = Some(chunk);
            }
        }
        self.item_work
            .unsaved
            .retain(|chunk| !written.contains(chunk));
        true
    }
}

#[cfg(test)]
mod tests;
