//! Items, animals and monsters across restarts and crashes.
//!
//! Why: what a player dropped has to be there when they come back for it, and
//! so has the herd they bred.
//! Done: a chunk's entities come with the chunk and leave with it; a save writes
//! them into the entity files; one that appears, changes, crosses into another
//! chunk or vanishes goes into the tick's journal. A step of an animal does not,
//! so after a crash it stands where it was last recorded.
//! TODO: the same for experience orbs, arrows and falling blocks.
//!
//! Sources: `storage/entities.rs` and `storage/mobs.rs` for the format.

use std::collections::{BTreeMap, BTreeSet};

use super::Game;
use super::animals::AnimalKind;
use super::monsters::MonsterKind;
use crate::server::log;
use crate::server::world::view::chunk_of;
use crate::storage::entities::GroundItem;
use crate::storage::journal::Edit;
use crate::storage::mobs::SavedMob;
use crate::storage::nbt::Tag;

pub(super) type ChunkPos = (i32, i32);

/// An entity that is kept in the entity files.
pub(super) trait Kept {
    fn uuid(&self) -> [u8; 16];
    fn position(&self) -> [f64; 3];
    /// The chunk whose entity file has it.
    fn saved_in(&mut self) -> &mut Option<ChunkPos>;
    /// As it stands in a file; none if it is dying.
    fn tag(&self) -> Option<Tag>;

    fn chunk(&self) -> ChunkPos {
        let [x, _, z] = self.position();
        chunk_of(x, z)
    }

    /// The journal record of it with `tag`, or of its end.
    fn edit(&mut self, tag: Option<Tag>) -> Edit {
        Edit::Entity {
            uuid: self.uuid(),
            chunk: self.chunk(),
            saved_in: *self.saved_in(),
            tag,
        }
    }
}

/// What differs from what is on the disk.
#[derive(Debug, Default)]
pub(in crate::server::game) struct EntityWork {
    /// Entities that changed since the journal was last written.
    changed: BTreeSet<i32>,
    /// Records of those that vanished since then.
    gone: Vec<Edit>,
    /// Chunks whose entities changed since the entity files were written.
    unsaved: BTreeSet<ChunkPos>,
}

impl EntityWork {
    /// Notes that an entity appeared or changed in `chunk`.
    pub(super) fn note(&mut self, entity_id: i32, chunk: ChunkPos) {
        self.changed.insert(entity_id);
        self.unsaved.insert(chunk);
    }

    /// Notes that the entities of `chunk` moved or grew older, which needs no
    /// record.
    pub(super) fn note_age(&mut self, chunk: ChunkPos) {
        self.unsaved.insert(chunk);
    }

    /// Notes that an entity went from one chunk into another.
    pub(super) fn note_crossing(&mut self, entity_id: i32, from: ChunkPos, to: ChunkPos) {
        self.unsaved.insert(from);
        self.note(entity_id, to);
    }

    /// Notes that `entity` was taken out of the world.
    pub(super) fn note_gone(&mut self, entity_id: i32, entity: &mut impl Kept) {
        self.changed.remove(&entity_id);
        self.gone.push(entity.edit(None));
        self.unsaved.insert(entity.chunk());
    }

    /// Whether the chunk has to stay loaded until the next save.
    pub(in crate::server::game) fn is_unsaved(&self, chunk: ChunkPos) -> bool {
        self.unsaved.contains(&chunk)
    }
}

/// An entity of a file that RustMC can put into the world.
enum Readable {
    Item(Box<GroundItem>),
    Animal(AnimalKind, Box<SavedMob>),
    Monster(MonsterKind, Box<SavedMob>),
}

impl Readable {
    fn uuid(&self) -> [u8; 16] {
        match self {
            Self::Item(item) => item.uuid,
            Self::Animal(_, mob) | Self::Monster(_, mob) => mob.placed.uuid,
        }
    }
}

impl Game {
    /// Reads a saved entity; none if it has to stay in its file as it is.
    fn read_entity(&self, tag: &Tag, chunk: ChunkPos) -> Option<Readable> {
        if let Some(item) = GroundItem::read(tag, chunk, |item| self.items.max_stack(item)) {
            return Some(Readable::Item(Box::new(item)));
        }
        let mob = Box::new(SavedMob::read(tag, chunk)?);
        if let Some(kind) = AnimalKind::parse(&mob.id) {
            self.animal_types.get(kind)?;
            Some(Readable::Animal(kind, mob))
        } else {
            let kind = MonsterKind::parse(&mob.id)?;
            self.monster_types.get(kind)?;
            Some(Readable::Monster(kind, mob))
        }
    }

    /// Puts the saved `entities` of a chunk into the world.
    pub(in crate::server::game) fn add_saved_entities(
        &mut self,
        chunk: ChunkPos,
        entities: &[Tag],
    ) {
        for tag in entities {
            self.add_saved_entity(chunk, tag, Some(chunk));
        }
    }

    fn add_saved_entity(&mut self, chunk: ChunkPos, tag: &Tag, saved_in: Option<ChunkPos>) {
        let Some(entity) = self.read_entity(tag, chunk) else {
            return;
        };
        // One that crossed into this chunk before it was loaded.
        if self.is_in_world(&entity.uuid()) {
            return;
        }
        match entity {
            Readable::Item(item) => self.add_saved_item(*item, saved_in),
            Readable::Animal(kind, mob) => {
                self.add_animal(kind, *mob, saved_in);
            }
            Readable::Monster(kind, mob) => {
                self.add_monster(kind, *mob, saved_in);
            }
        }
    }

    fn is_in_world(&self, uuid: &[u8; 16]) -> bool {
        self.drops.values().any(|item| item.uuid() == *uuid)
            || self.animals.values().any(|animal| animal.uuid == *uuid)
            || self.monsters.values().any(|monster| monster.uuid == *uuid)
    }

    /// Brings one entity to the state of a journal record.
    pub(in crate::server::game) fn replay_entity(
        &mut self,
        uuid: &[u8; 16],
        chunk: ChunkPos,
        saved_in: Option<ChunkPos>,
        tag: Option<&Tag>,
    ) {
        self.drops.retain(|_, known| known.uuid() != *uuid);
        self.animals.retain(|_, known| known.uuid != *uuid);
        self.monsters.retain(|_, known| known.uuid != *uuid);
        if let Some(tag) = tag {
            self.add_saved_entity(chunk, tag, saved_in);
        }
        self.entity_work.unsaved.insert(chunk);
        self.entity_work.unsaved.extend(saved_in);
    }

    /// Takes the entities of unloaded chunks out of the world; they are saved.
    pub(in crate::server::game) fn forget_entities(&mut self, gone: impl Fn(ChunkPos) -> bool) {
        self.drops.retain(|_, item| !gone(item.chunk()));
        self.animals.retain(|_, animal| !gone(animal.chunk()));
        self.monsters.retain(|_, monster| !gone(monster.chunk()));
    }

    /// The living and the lying, whatever they are.
    fn kept_entities(&self) -> impl Iterator<Item = &dyn Kept> {
        let items = self.drops.values().map(|item| item as &dyn Kept);
        let animals = self.animals.values().map(|animal| animal as &dyn Kept);
        let monsters = self.monsters.values().map(|monster| monster as &dyn Kept);
        items.chain(animals).chain(monsters)
    }

    fn kept_entities_mut(&mut self) -> impl Iterator<Item = &mut dyn Kept> {
        let items = self.drops.values_mut().map(|item| item as &mut dyn Kept);
        let animals = self.animals.values_mut();
        let monsters = self.monsters.values_mut();
        items
            .chain(animals.map(|animal| animal as &mut dyn Kept))
            .chain(monsters.map(|monster| monster as &mut dyn Kept))
    }

    /// Journal records of the entities that changed this tick.
    pub(in crate::server::game) fn take_entity_edits(&mut self) -> Vec<Edit> {
        let mut edits = std::mem::take(&mut self.entity_work.gone);
        for id in std::mem::take(&mut self.entity_work.changed) {
            let entity: &mut dyn Kept = if let Some(item) = self.drops.get_mut(&id) {
                item
            } else if let Some(animal) = self.animals.get_mut(&id) {
                animal
            } else if let Some(monster) = self.monsters.get_mut(&id) {
                monster
            } else {
                continue;
            };
            if let Some(tag) = entity.tag() {
                edits.push(entity.edit(Some(tag)));
            }
        }
        edits
    }

    /// Entities a save had to leave out, because the chunk they are in is still
    /// being loaded. Only the journal has them.
    pub(in crate::server::game) fn entities_not_in_files(&self) -> BTreeSet<[u8; 16]> {
        self.kept_entities()
            .filter(|entity| self.entity_work.is_unsaved(entity.chunk()))
            .map(Kept::uuid)
            .collect()
    }

    /// Writes the entities that are not in the entity files yet; `false` if
    /// that failed.
    pub(in crate::server::game) fn save_entity_files(&mut self, timestamp: u32) -> bool {
        // What a chunk that is still being loaded has in its file is not
        // known yet, so it waits.
        let mut entities: BTreeMap<ChunkPos, Vec<Tag>> = self
            .entity_work
            .unsaved
            .iter()
            .filter(|chunk| self.store.is_loaded(**chunk))
            .map(|chunk| (*chunk, Vec::new()))
            .collect();
        for entity in self.kept_entities() {
            if let Some(entities) = entities.get_mut(&entity.chunk()) {
                entities.extend(entity.tag());
            }
        }
        let written: BTreeSet<ChunkPos> = entities.keys().copied().collect();
        let is_readable = |tag: &Tag, chunk| self.read_entity(tag, chunk).is_some();
        let files = &self.source.files;
        if let Err(error) = files.save_entities(entities, is_readable, timestamp) {
            log::event("save_failed", &[("what", &"entities"), ("error", &error)]);
            return false;
        }
        for entity in self.kept_entities_mut() {
            let chunk = entity.chunk();
            if written.contains(&chunk) {
                *entity.saved_in() = Some(chunk);
            }
        }
        self.entity_work
            .unsaved
            .retain(|chunk| !written.contains(chunk));
        true
    }

    /// Whether somebody sees `chunk`, so what lives in it moves. `known` holds
    /// the answers of this tick.
    pub(super) fn is_watched(&self, chunk: ChunkPos, known: &mut BTreeMap<ChunkPos, bool>) -> bool {
        *known.entry(chunk).or_insert_with(|| {
            let mut players = self.players.values();
            players.any(|player| player.view.contains(chunk))
        })
    }
}

#[cfg(test)]
mod tests;
