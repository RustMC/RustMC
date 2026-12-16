//! Unit tests for the stage scheduler.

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
