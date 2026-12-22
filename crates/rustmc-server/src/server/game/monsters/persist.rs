//! Monsters between the world and its files.
//!
//! Why: a monster that was near a player must not vanish because the server
//! restarted, or a world would be safer after a restart.
//! Done: what each kind adds to the tags all mobs have.
//! TODO: the fuse of a creeper about to explode starts again; what monsters wear
//! is kept but not shown.
//!
//! Sources: the files the official 26.3 server wrote (docs/provenance/saved-files.md).

use super::{Monster, MonsterKind};
use crate::server::game::entity_files::{ChunkPos, Kept};
use crate::storage::mobs::SavedMob;
use crate::storage::nbt::{Tag, compound};

/// What a mob holds and wears. A skeleton without a bow would not shoot on the
/// official server.
const EQUIPMENT: &str = "equipment";

impl Kept for Monster {
    fn uuid(&self) -> [u8; 16] {
        self.uuid
    }

    fn position(&self) -> [f64; 3] {
        self.position
    }

    fn saved_in(&mut self) -> &mut Option<ChunkPos> {
        &mut self.saved_in
    }

    fn tag(&self) -> Option<Tag> {
        if !self.is_alive() {
            return None;
        }
        let mut mob = SavedMob::new(
            self.kind.entity_id_name(),
            self.uuid,
            self.position,
            self.yaw,
            self.health,
        );
        mob.placed.velocity = self.velocity;
        mob.placed.on_ground = self.on_ground;
        mob.pitch = self.pitch;
        if self.kind == MonsterKind::Skeleton {
            let bow = compound(&[
                ("id", Tag::String("minecraft:bow".to_owned())),
                ("count", Tag::Int(1)),
            ]);
            let holds = compound(&[("mainhand", bow)]);
            mob.other.insert(EQUIPMENT.to_owned(), holds);
        }
        mob.other.extend(self.other.clone());
        self.exposure.write(&mut mob.other, self.position[1]);
        Some(mob.tag())
    }
}
