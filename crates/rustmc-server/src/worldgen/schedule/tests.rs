//! Unit tests for the stage scheduler.
//!
//! Why: work done twice is slow, and work that waits for itself never ends.

use std::collections::HashSet;

use super::*;

/// Runs everything that is ready, returning the order of tasks.
fn drain(schedule: &mut Schedule<Need>) -> Vec<Need> {
    let mut order = Vec::new();
    while let Some(task) = schedule.take() {
        assert_eq!(
            task.inputs,
            needs(task.position, task.stage),
            "every input is there, in order"
        );
        let need = (task.position, task.stage);
        order.push(need);
        schedule.finish(
            task.position,
            task.stage,
            (task.stage != Stage::Send).then_some(need),
        );
    }
    order
}

#[test]
fn one_chunk_needs_each_piece_once() {
    let mut schedule = Schedule::new(1_000);
    schedule.ask((0, 0));
    let order = drain(&mut schedule);
    let count = |stage| order.iter().filter(|(_, s)| *s == stage).count();
    assert_eq!(count(Stage::Terrain), 49);
    assert_eq!(count(Stage::Decorate), 25);
    assert_eq!(count(Stage::Finish), 9);
    assert_eq!(count(Stage::Send), 1);
    assert_eq!(order.iter().collect::<HashSet<_>>().len(), order.len());
}

#[test]
fn neighbours_reuse_kept_pieces_and_the_first_request_comes_first() {
    let mut schedule = Schedule::new(1_000);
    schedule.ask((0, 0));
    drain(&mut schedule);
    schedule.ask((1, 0));
    let order = drain(&mut schedule);
    assert_eq!(
        order.iter().filter(|(_, s)| *s == Stage::Terrain).count(),
        7,
        "one new column"
    );
    schedule.ask((40, 0));
    schedule.ask((-40, 0));
    let order = drain(&mut schedule);
    let sent: Vec<_> = order
        .iter()
        .filter(|(_, s)| *s == Stage::Send)
        .map(|(p, _)| *p)
        .collect();
    assert_eq!(sent, [(40, 0), (-40, 0)]);
}

#[test]
fn dropped_pieces_are_made_again_and_memory_stays_bounded() {
    let mut schedule = Schedule::new(8);
    for x in 0..60 {
        schedule.ask((x * 3, 0));
        let sent = drain(&mut schedule)
            .into_iter()
            .filter(|(_, s)| *s == Stage::Send)
            .count();
        assert_eq!(sent, 1);
        assert!(schedule.len() <= 8, "{} pieces", schedule.len());
    }
    schedule.ask((0, 0));
    assert!(
        drain(&mut schedule).contains(&((0, 0), Stage::Send)),
        "asked again after dropping"
    );
}

#[test]
fn readers_are_the_inverse_of_needs() {
    for stage in [Stage::Terrain, Stage::Decorate, Stage::Finish, Stage::Send] {
        for next in [Stage::Terrain, Stage::Decorate, Stage::Finish, Stage::Send] {
            let from: Vec<_> = around((0, 0))
                .filter(|reader| needs(*reader, next).contains(&((0, 0), stage)))
                .collect();
            let expected: Vec<_> = match readers(stage).iter().find(|(reader, _)| *reader == next) {
                Some((_, true)) => around((0, 0)).collect(),
                Some((_, false)) => vec![(0, 0)],
                None => Vec::new(),
            };
            assert_eq!(from, expected, "{stage:?} read by {next:?}");
        }
    }
}

/// Runs everything that is ready and returns the chunks sent.
fn run_all(schedule: &mut Schedule<()>) -> Vec<Position> {
    let mut sent = Vec::new();
    while let Some(task) = schedule.take() {
        let last = task.stage == Stage::Send;
        if last {
            sent.push(task.position);
        }
        schedule.finish(task.position, task.stage, (!last).then_some(()));
    }
    sent
}

#[test]
fn a_cancelled_chunk_leaves_nothing_behind() {
    let mut schedule: Schedule<()> = Schedule::new(0);
    schedule.ask((0, 0));
    schedule.cancel((0, 0));
    assert!(schedule.is_empty());
    assert!(schedule.take().is_none());
    // Chunks far apart share nothing, so this bounds what a traveller costs.
    for x in 0..50 {
        schedule.ask((x * 100, 0));
        schedule.cancel((x * 100, 0));
    }
    assert!(schedule.is_empty());
}

#[test]
fn cancelling_keeps_what_other_chunks_need() {
    let mut schedule = Schedule::new(0);
    for x in 0..4 {
        schedule.ask((x, 0));
    }
    schedule.cancel((1, 0));
    schedule.cancel((1, 0));
    schedule.cancel((90, 90));
    assert_eq!(run_all(&mut schedule), [(0, 0), (2, 0), (3, 0)]);
}

#[test]
fn a_chunk_can_be_cancelled_midway_and_asked_for_again() {
    for steps in 0..60 {
        let mut schedule = Schedule::new(8);
        schedule.ask((0, 0));
        let mut sent = Vec::new();
        for _ in 0..steps {
            let Some(task) = schedule.take() else { break };
            // Cancelled while this task is at work.
            schedule.cancel((0, 0));
            let last = task.stage == Stage::Send;
            if last {
                sent.push(task.position);
            }
            schedule.finish(task.position, task.stage, (!last).then_some(()));
            schedule.ask((0, 0));
        }
        sent.extend(run_all(&mut schedule));
        assert!(
            !sent.is_empty() && sent.iter().all(|p| *p == (0, 0)),
            "{steps}"
        );
    }
}

#[test]
fn a_replaced_piece_is_what_later_chunks_read() {
    let mut schedule = Schedule::new(1_000);
    assert!(!schedule.holds((0, 0), Stage::Finish));
    schedule.replace((0, 0), Stage::Finish, "never made");
    let finish_as = |schedule: &mut Schedule<&'static str>, during: Option<&'static str>| {
        let mut read = Vec::new();
        while let Some(task) = schedule.take() {
            let own = (task.position, task.stage) == ((0, 0), Stage::Finish);
            if let (true, Some(value)) = (own, during) {
                assert!(schedule.holds((0, 0), Stage::Finish));
                schedule.replace((0, 0), Stage::Finish, value);
            }
            if task.stage == Stage::Send {
                read = task.inputs;
            }
            let value = (task.stage != Stage::Send).then_some("made");
            schedule.finish(task.position, task.stage, value);
        }
        read
    };
    // Changed while it was being made.
    schedule.ask((0, 0));
    assert_eq!(finish_as(&mut schedule, Some("edited"))[4], "edited");
    // Changed afterwards, and read by a neighbour: its west is (0, 0).
    schedule.replace((0, 0), Stage::Finish, "edited again");
    schedule.ask((1, 0));
    assert_eq!(finish_as(&mut schedule, None)[3], "edited again");
}

#[test]
fn fewer_pieces_are_kept_as_soon_as_the_limit_falls() {
    let mut schedule = Schedule::new(1_000);
    schedule.ask((0, 0));
    drain(&mut schedule);
    let all = schedule.len();
    assert!(all > 80, "{all}");
    schedule.set_keep(10);
    assert!(schedule.len() <= 10, "{}", schedule.len());
    // What was dropped is made again, and only that.
    schedule.set_keep(1_000);
    schedule.ask((0, 0));
    assert_eq!(drain(&mut schedule).last(), Some(&((0, 0), Stage::Send)));
}

#[test]
fn explorers_far_apart_do_not_have_terrain_made_twice() {
    // Eight players walk ten chunks, each asking for a new row of 25 a step.
    let made = |keep| {
        let mut schedule = Schedule::new(keep);
        let mut order = Vec::new();
        for step in 0..10 {
            for player in 0..8 {
                for z in 0..25 {
                    schedule.ask((step, player * 1_000 + z));
                }
            }
            order.extend(drain(&mut schedule));
        }
        order
    };
    let twice = |order: Vec<Need>| order.len() - order.iter().collect::<HashSet<_>>().len();
    assert!(twice(made(1_024)) > 1_000, "the limit matters");
    assert_eq!(twice(made(1_024 + 7 * 512)), 0);
}
