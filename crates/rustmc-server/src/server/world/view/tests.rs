//! Unit tests for `server::world::view`.
//!
//! Why: a client that gets chunks in the wrong order or too fast sees holes.

use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use super::*;
use crate::server::connection::Event;
use crate::server::world::flat::Flat;
use crate::server::world::workers::{ChunkWorkers, ColumnSource};
use crate::storage::world_files::WorldFiles;

fn ids(out: &[Outgoing]) -> Vec<u32> {
    out.iter()
        .map(|o| match o {
            Outgoing::Packet(p) => p.id,
            Outgoing::Reused(p) => p.packet().id,
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

#[test]
fn recentering_moves_the_cache_centre_and_forgets_far_chunks() {
    let mut view = View::new((0, 0), 2);
    assert!(view.contains((2, -2)));
    assert!(!view.contains((3, 0)));
    assert!(view.touches((3, 3)) && !view.touches((4, 0)));
    view.sent.insert((-2, 0));
    view.sent.insert((2, 0));
    assert!(view.recenter((0, 0)).is_empty());
    let out = view.recenter((1, 0));
    assert_eq!(
        ids(&out),
        [
            clientbound::SET_CHUNK_CACHE_CENTER,
            clientbound::FORGET_LEVEL_CHUNK
        ]
    );
    let Outgoing::Packet(forget) = &out[1] else {
        panic!("forget expected");
    };
    let mut expected = 0i32.to_be_bytes().to_vec();
    expected.extend((-2i32).to_be_bytes());
    assert_eq!(forget.body, expected, "chunk Z then chunk X");
    assert!(view.has_sent((2, 0)));
}

#[test]
fn the_client_rate_sizes_later_batches_within_bounds() {
    let mut view = View::new((0, 0), 2);
    view.batch_received(4.2);
    assert_eq!(view.batch_size, 5);
    view.batch_received(1e9);
    assert_eq!(view.batch_size, MAX_BATCH);
    view.batch_received(f32::NAN);
    assert_eq!(view.batch_size, MAX_BATCH, "invalid rates are ignored");
}

#[test]
fn batches_send_generated_chunks_nearest_first_one_batch_at_a_time() {
    let tables = Arc::new(crate::server::world::flat::tables());
    let flat = Flat::resolve(&tables).expect("flat ground");
    let world = std::env::temp_dir().join(format!("rustmc-view-test-{}", std::process::id()));
    let source = Arc::new(ColumnSource {
        files: WorldFiles::new(&world),
        flat,
        tables: Arc::clone(&tables),
    });
    let (results, inbox) = sync_channel(64);
    let workers = ChunkWorkers::spawn(2, source, results).expect("workers");
    let mut store = ChunkStore::new(workers, tables);
    let mut view = View::new((0, 0), 1);
    assert!(
        view.next_batch(&mut store).is_none(),
        "nothing generated yet"
    );
    for _ in 0..9 {
        match inbox.recv_timeout(Duration::from_secs(30)).expect("chunk") {
            Event::ChunkReady(ready) => store.insert(*ready),
            other => panic!("unexpected {other:?}"),
        }
    }
    let batch = view.next_batch(&mut store).expect("batch");
    let ids = ids(&batch);
    assert_eq!(ids.first(), Some(&clientbound::CHUNK_BATCH_START));
    assert_eq!(ids.last(), Some(&clientbound::CHUNK_BATCH_FINISHED));
    assert_eq!(ids.len(), 2 + INITIAL_BATCH);
    assert!(view.has_sent((0, 0)), "the centre goes first");
    assert!(view.next_batch(&mut store).is_none(), "one batch in flight");
    view.batch_received(1.0);
    assert!(
        view.next_batch(&mut store).is_none(),
        "every chunk already sent"
    );
}

#[test]
fn a_view_larger_than_one_look_is_sent_whole_also_after_a_move() {
    const RADIUS: u8 = 6;
    let tables = Arc::new(crate::server::world::flat::tables());
    let flat = Flat::resolve(&tables).expect("flat ground");
    let world = std::env::temp_dir().join(format!("rustmc-view-whole-{}", std::process::id()));
    let source = Arc::new(ColumnSource {
        files: WorldFiles::new(&world),
        flat,
        tables: Arc::clone(&tables),
    });
    let (results, inbox) = sync_channel(512);
    let workers = ChunkWorkers::spawn(2, source, results).expect("workers");
    let mut store = ChunkStore::new(workers, tables);
    let mut view = View::new((0, 0), RADIUS);
    let row = 2 * usize::from(RADIUS) + 1;
    let whole = row * row;
    assert!(whole > 2 * LOOK_AHEAD);
    let mut fill = |view: &mut View| {
        let mut chunks = 0;
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            while let Ok(Event::ChunkReady(ready)) = inbox.recv_timeout(Duration::from_millis(1)) {
                store.insert(*ready);
            }
            if let Some(batch) = view.next_batch(&mut store) {
                chunks += batch.len() - 2;
                view.batch_received(20.0);
            }
            if view.sent.len() == whole {
                break;
            }
        }
        chunks
    };
    assert_eq!(fill(&mut view), whole);
    // One step aside and back: only the row that went out of view comes again.
    view.recenter((1, 0));
    assert_eq!(fill(&mut view), row);
    view.recenter((0, 0));
    assert_eq!(fill(&mut view), row);
}

#[test]
fn moving_view_keeps_square_shells_and_prefers_travel_direction() {
    let east = ordered_view((0, 0), 3, (1, 0));
    let west = ordered_view((0, 0), 3, (-1, 0));
    assert_eq!(east.len(), 49);
    assert_eq!(east[0], (0, 0));
    assert_eq!(east[1], (1, -1));
    assert_eq!(west[1], (-1, -1));
    assert!(
        east.windows(2).all(
            |pair| pair[0].0.abs().max(pair[0].1.abs()) <= pair[1].0.abs().max(pair[1].1.abs())
        )
    );
    assert_eq!(
        east.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        49
    );
    assert_eq!(
        west.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        49
    );
}
