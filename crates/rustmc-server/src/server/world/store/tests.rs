//! Edits next to a chunk's edge, on the operator's data.
//!
//! Why: light crosses chunk borders, and an edit there is easily lost.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use super::*;
use crate::protocol::ids::ProtocolIds;
use crate::server::connection::Event;
use crate::server::world::flat::Flat;
use crate::server::world::workers::ColumnSource;
use crate::storage::world_files::WorldFiles;

/// Chunks on each side of the origin.
const RADIUS: i32 = 2;

/// What came with each chunk for its chests and furnaces.
type Held = HashMap<(i32, i32), Arc<[Tag]>>;

fn load(store: &mut ChunkStore, inbox: &Receiver<Event>) -> Held {
    let view = (-RADIUS..=RADIUS).flat_map(|z| (-RADIUS..=RADIUS).map(move |x| (x, z)));
    for position in view.clone() {
        store.request(position);
    }
    let mut held = Held::new();
    for _ in view {
        match inbox.recv_timeout(Duration::from_secs(60)).expect("chunk") {
            Event::ChunkReady(ready) => {
                let position = (ready.column.x, ready.column.z);
                held.insert(position, Arc::clone(&ready.block_entities));
                store.insert(*ready);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    held
}

#[test]
#[ignore = "needs RUSTMC_VANILLA_DATA and RUSTMC_CHUNK_REGISTRY; run in release mode"]
fn an_edit_at_the_edge_lights_the_next_chunk_and_outlives_unloading() {
    let variable = |name| PathBuf::from(std::env::var_os(name).expect(name));
    let table = std::fs::read_to_string(variable("RUSTMC_CHUNK_REGISTRY")).expect("table");
    let tables = Arc::new(RegistryTables::from_provisioned(&table).expect("tables"));
    let source = Arc::new(ColumnSource {
        // Nothing is written here, so only the engine can know of the edit.
        files: WorldFiles::new(&std::env::temp_dir().join("rustmc-store-test-absent")),
        flat: Flat::resolve(&tables).expect("flat ground"),
        tables: Arc::clone(&tables),
    });
    let (results, inbox) = sync_channel(64);
    let data = variable("RUSTMC_VANILLA_DATA");
    let ids = ProtocolIds::load(&data).expect("ids");
    let workers =
        ChunkWorkers::spawn_vanilla(4, &data, 2026, source, &ids, None, results).expect("engine");
    let lamp = workers
        .vanilla_blocks()
        .and_then(|blocks| blocks.default_state("minecraft:glowstone"))
        .expect("glowstone");
    let mut store = ChunkStore::new(workers, tables);
    load(&mut store, &inbox);

    let body = |store: &mut ChunkStore, at| store.packet(at).expect("packet").packet().body.clone();
    let (beside, far) = ((1, 0), (-1, 0));
    let (beside_before, far_before) = (body(&mut store, beside), body(&mut store, far));
    assert!(store.set_block(15, 200, 8, u32::from(lamp)).is_some());
    assert!(
        body(&mut store, beside) != beside_before,
        "shines next door"
    );
    assert!(body(&mut store, far) == far_before, "not 16 blocks away");

    // At the edge of what is loaded, the light has to wait for the rest.
    let edge = (RADIUS, 0);
    let edge_before = body(&mut store, edge);
    let next_to_edge = RADIUS * 16 - 1;
    assert!(
        store
            .set_block(next_to_edge, 200, 8, u32::from(lamp))
            .is_some()
    );
    assert!(store.packet(edge).is_none(), "three chunks are missing");
    for _ in 0..3 {
        match inbox.recv_timeout(Duration::from_secs(60)).expect("chunk") {
            Event::ChunkReady(ready) => store.insert(*ready),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(body(&mut store, edge) != edge_before);

    let edited = body(&mut store, beside);
    // What the chests held then has to come back with the blocks.
    let chest = |chunk| vec![Tag::String(format!("chest in {chunk:?}"))];
    store.mark_saved(&[(0, 0), (1, 0)], chest);
    store.unload_unviewed(|_| false);
    assert!(store.block(15, 200, 8).is_none(), "unloaded");
    let held = load(&mut store, &inbox);
    assert_eq!(held[&(0, 0)][..], chest((0, 0)));
    assert_eq!(held[&(1, 0)][..], chest((1, 0)));
    assert!(held[&(0, 1)].is_empty(), "never saved");
    assert_eq!(store.block(15, 200, 8), Some(u32::from(lamp)));
    assert!(
        body(&mut store, beside) == edited,
        "the same from the engine"
    );
}
