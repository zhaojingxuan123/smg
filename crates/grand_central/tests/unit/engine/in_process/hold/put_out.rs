//! A band that may put a placed request out, in a host's own process, from
//! the document to the refusal: an entry of an admission's `bands` says
//! `can_preempt`, an arrival of its bands that takes a ticket puts one
//! placed request of a lower band out, and the end of that request hands
//! its room to the ticket.

use std::{
    future::Future,
    num::NonZeroU16,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::engine::{Preemptible, Refusal};

/// `document`, whose admission `batch` lists one entry: the bands from -10
/// to -1, which may put a placed request of a lower band out.
fn putting_out(mut document: PolicySpec) -> PolicySpec {
    let entry = json!({ "priority": { "min": -10, "max": -1 }, "can_preempt": true });
    let batch = document.admissions.get_mut("batch");
    batch.expect("the admission").bands = vec![serde_json::from_value(entry).expect("an entry")];
    document
}

/// The engine of an admission whose load limit counts two requests, over
/// two workers of one send each, under entries that may put a request out
/// ([`putting_out`]): it holds `queue_size` tickets at the most.
fn engine_of_two(queue_size: u16) -> &'static InProcess {
    let load_limits = json!([{ "used": { "sent.requests": 1 }, "capacity": 1 }]);
    let document = holding(stock("round_robin"), 1, load_limits, queue_size);
    hosted(&putting_out(document))
}

/// What the wait `wait` ends with, where its request was put out: `None`
/// while it was not. One poll, with a waker that wakes nobody.
fn put_out(wait: &Preemptible) -> Option<Unplaced> {
    let mut ended = pin!(wait.preempted());
    let mut cx = Context::from_waker(Waker::noop());
    match ended.as_mut().poll(&mut cx) {
        Poll::Ready(refusal) => Some(refusal),
        Poll::Pending => None,
    }
}

/// How many requests of the band -100 `engine` counted as put out by an
/// arrival of a band outside the contract's four: `None` while it counted
/// none, since a pair with such a band is told only where it counted.
fn counted_out(engine: &InProcess) -> Option<u64> {
    let mut count = None;
    let document = engine.in_force();
    let admitted = document.spec.engine().admitted();
    admitted.expect("an admission is on").put_outs(|row| {
        if row.admission == "batch" && row.band == Some(-100) && row.by.is_none() {
            count = Some(row.count);
        }
    });
    count
}

/// An arrival of a band whose entry says `can_preempt` finds the load limit
/// full: it takes a ticket, and the request of the lower band that was
/// placed last is put out. That request's wait ends with the refusal of its
/// own kind, under a hint of one second, and no byte of its answer may go.
/// The request placed first stands. Where the host ends the request put
/// out and lets its wait go, the arrival's ticket takes its turn in that
/// call: no report and no pass of the upkeep comes between.
#[tokio::test]
async fn an_arrival_with_the_right_puts_out_the_request_placed_last_and_takes_its_room() {
    let engine = engine_of_two(4);
    let members = PublishedList::new(pool(2));
    let place = |priority: i32, ticket: Option<Ticket>| {
        let request = request(priority, 0, ticket, WorkerLists::Single(members.lent()));
        engine.preemptible(|| engine.place(&request))
    };
    let (first, first_wait) = place(-100, None);
    let (second, second_wait) = place(-100, None);
    let (first, second) = (first.expect("room"), second.expect("room"));
    let first_wait = first_wait.expect("a band under the entry is listed");
    let second_wait = second_wait.expect("a band under the entry is listed");
    assert_eq!(counted_out(engine), None, "nobody was put out yet");

    let (arrival, own_wait) = place(-5, None);
    let Err(Unplaced::Held(ticket)) = arrival.map(|_| ()) else {
        panic!("the load limit is full: the arrival takes a ticket");
    };
    assert!(
        own_wait.is_none(),
        "a request that is not placed is listed nowhere"
    );
    assert!(
        put_out(&first_wait).is_none(),
        "the request placed first stands"
    );
    let refusal = put_out(&second_wait).expect("the request placed last is put out");
    let retry_after = NonZeroU16::new(1);
    assert_eq!(refusal.refusal(), Some(Refusal::Preempted { retry_after }));
    assert!(!second_wait.first_byte(), "no byte of its answer may go");
    assert_eq!(counted_out(engine), Some(1));
    assert_eq!(
        held(engine),
        (vec![2.0], 2),
        "its part stands until its host ends it"
    );

    // The host ends the request it was told to give up, then lets the wait
    // go: the room is handed to the ticket there.
    drop(second);
    drop(second_wait);
    assert_eq!(engine.turn(ticket).await, Turn::Now);
    assert_eq!(held(engine).0, [2.0], "the turn booked the arrival's part");
    let (placed, wait) = place(-5, Some(ticket));
    let placed = placed.expect("its turn came");
    assert!(
        wait.is_none(),
        "no entry with the right lies over the arrival's band"
    );
    // One arrival, one request put out: the first stands to its first byte.
    assert!(put_out(&first_wait).is_none());
    assert!(first_wait.first_byte());
    drop((first, placed, first_wait));
}

/// A host that lets the wait go ahead of the request's end hands nothing on
/// at that drop: the request's part still stands booked. The room is owed,
/// and the upkeep's next pass behind the request's end hands it on. The
/// load limit stands crossed all along: it clears at a quarter of its
/// ceiling, and one request stays placed. So no pass gives the ticket a
/// turn by the order's own rule.
#[tokio::test]
async fn a_wait_let_go_ahead_of_the_requests_end_leaves_its_room_to_the_upkeep() {
    let load_limits = json!([
        { "used": { "sent.requests": 1 }, "capacity": 1, "reopen": 0.25 },
    ]);
    let document = holding(stock("round_robin"), 1, load_limits, 4);
    let engine = hosted(&putting_out(document));
    let members = PublishedList::new(pool(2));
    let place = |priority: i32, ticket: Option<Ticket>| {
        let request = request(priority, 0, ticket, WorkerLists::Single(members.lent()));
        engine.preemptible(|| engine.place(&request))
    };
    let (first, first_wait) = place(-100, None);
    let (second, second_wait) = place(-100, None);
    let (arrival, _) = place(-5, None);
    let Err(Unplaced::Held(ticket)) = arrival.map(|_| ()) else {
        panic!("the load limit is full: the arrival takes a ticket");
    };
    let second_wait = second_wait.expect("listed");
    assert!(
        put_out(&second_wait).is_some(),
        "the request placed last is put out"
    );

    // The wait goes first: the request's part still stands booked, and no
    // ticket takes a turn.
    drop(second_wait);
    assert_eq!(held(engine), (vec![2.0], 2));
    drop(second);
    engine.sweep(Instant::now());
    assert_eq!(engine.turn(ticket).await, Turn::Now);
    assert_eq!(held(engine).0, [2.0], "the turn booked the arrival's part");
    drop((first, first_wait));
}

/// A pair of the contract's bands is told at zero where the arrival's entry
/// may put a request of the other band out, and no other pair is told
/// while nobody was put out.
#[test]
fn a_pair_of_named_bands_is_told_at_zero() {
    let load_limits = json!([{ "used": { "sent.requests": 1 }, "capacity": 1 }]);
    let mut document = holding(stock("round_robin"), 1, load_limits, 4);
    let batch = document.admissions.get_mut("batch");
    let batch = batch.expect("the admission");
    batch.priority = serde_json::from_value(json!({ "max": 0 })).expect("a range");
    let entry = json!({ "priority": { "min": 0, "max": 0 }, "can_preempt": true });
    batch.bands = vec![serde_json::from_value(entry).expect("an entry")];
    let engine = hosted(&document);
    let in_force = engine.in_force();
    let admitted = in_force.spec.engine().admitted();
    let mut rows = Vec::new();
    let admitted = admitted.expect("an admission is on");
    admitted.put_outs(|row| rows.push((row.band, row.by, row.count)));
    assert_eq!(rows, [(Some(-100), Some(0), 0)]);
}

/// A request whose host placed it by the plain call took no wait: nobody
/// puts it out. The arrival takes its ticket and waits as any held request
/// does.
#[test]
fn a_request_whose_host_took_no_wait_is_never_put_out() {
    let engine = engine_of_two(4);
    let members = PublishedList::new(pool(2));
    let place = |priority: i32| {
        let request = request(priority, 0, None, WorkerLists::Single(members.lent()));
        engine.place(&request)
    };
    let fitted: Vec<_> = (0..2).map(|_| place(-100).expect("room")).collect();
    let arrival = place(-5).map(|_| ());
    assert!(matches!(arrival, Err(Unplaced::Held(_))), "{arrival:?}");
    assert_eq!(counted_out(engine), None);
    assert_eq!(held(engine), (vec![2.0], 2));
    drop(fitted);
}

/// A request whose first byte went is put out by nobody, and neither is one
/// of the arrival's own entry: the arrival waits on its ticket.
#[test]
fn a_request_that_sent_its_first_byte_and_a_request_of_the_arrivals_entry_stand() {
    let engine = engine_of_two(4);
    let members = PublishedList::new(pool(2));
    let place = |priority: i32| {
        let request = request(priority, 0, None, WorkerLists::Single(members.lent()));
        engine.preemptible(|| engine.place(&request))
    };
    let (sent, sent_wait) = place(-100);
    let sent_wait = sent_wait.expect("listed");
    assert!(sent_wait.first_byte(), "its first byte goes");
    // A request of the entry's own bands is listed nowhere: no entry with
    // the right lies over it.
    let (peer, peer_wait) = place(-5);
    assert!(peer_wait.is_none());
    let (arrival, _) = place(-5);
    assert!(matches!(arrival.map(|_| ()), Err(Unplaced::Held(_))));
    assert!(put_out(&sent_wait).is_none());
    assert_eq!(counted_out(engine), None);
    drop((sent, peer, sent_wait));
}

/// A request that waited on a ticket is listed where it takes its turn up,
/// through the call that takes the wait: an arrival with the right puts it
/// out as it puts out a request that passed at once.
#[tokio::test]
async fn a_request_that_took_its_tickets_turn_up_may_be_put_out() {
    let engine = engine_of_two(4);
    let members = PublishedList::new(pool(2));
    let place = |priority: i32, ticket: Option<Ticket>| {
        let request = request(priority, 0, ticket, WorkerLists::Single(members.lent()));
        engine.preemptible(|| engine.place(&request))
    };
    let fitted: Vec<_> = (0..2).map(|_| place(-100, None)).collect();
    let (held_back, _) = place(-100, None);
    let Err(Unplaced::Held(ticket)) = held_back.map(|_| ()) else {
        panic!("the load limit is full: the request takes a ticket");
    };
    assert_eq!(counted_out(engine), None, "its band has no right");
    // Both requests that fit end, and the upkeep's pass gives the turn.
    drop(fitted);
    engine.sweep(Instant::now());
    assert_eq!(engine.turn(ticket).await, Turn::Now);
    let (turned, turned_wait) = place(-100, Some(ticket));
    let turned = turned.expect("its turn came");
    let turned_wait = turned_wait.expect("listed where it takes its turn up");
    // The other place goes to a request whose host took no wait: the one
    // that took its turn up is the one listed request.
    let plain = request(-100, 0, None, WorkerLists::Single(members.lent()));
    let plain = engine.place(&plain).expect("room");
    let (arrival, _) = place(-5, None);
    assert!(matches!(arrival.map(|_| ()), Err(Unplaced::Held(_))));
    assert!(
        put_out(&turned_wait).is_some(),
        "the request that took its turn up is put out"
    );
    assert_eq!(counted_out(engine), Some(1));
    drop((turned, plain, turned_wait));
}

/// The room of a request put out is not kept for the arrival: it goes to
/// the order's first ticket. And an arrival behind a ticket of its own band
/// puts nobody out: the room would go to that ticket.
#[tokio::test]
async fn an_arrival_behind_a_ticket_of_its_band_puts_nobody_out() {
    let engine = engine_of_two(4);
    let members = PublishedList::new(pool(2));
    let place = |priority: i32, ticket: Option<Ticket>| {
        let request = request(priority, 0, ticket, WorkerLists::Single(members.lent()));
        engine.preemptible(|| engine.place(&request))
    };
    let fitted: Vec<_> = (0..2).map(|_| place(-100, None)).collect();
    let (first, _) = place(-5, None);
    let Err(Unplaced::Held(first)) = first.map(|_| ()) else {
        panic!("the load limit is full: the arrival takes a ticket");
    };
    assert_eq!(counted_out(engine), Some(1));
    // A second arrival of the band stands behind the first one's ticket.
    let (second, _) = place(-5, None);
    assert!(matches!(second.map(|_| ()), Err(Unplaced::Held(_))));
    assert_eq!(
        counted_out(engine),
        Some(1),
        "one request was put out, for the first"
    );
    // The request put out ends: the first ticket takes the room.
    let mut out = None;
    let mut stands = Vec::new();
    for (placement, wait) in fitted {
        let wait = wait.expect("listed");
        if put_out(&wait).is_some() {
            out = Some((placement, wait));
        } else {
            stands.push((placement, wait));
        }
    }
    let (placement, wait) = out.expect("one of the two was put out");
    drop(placement);
    drop(wait);
    assert_eq!(engine.turn(first).await, Turn::Now);
    drop(stands);
}

/// An arrival that the admission's cap refuses takes no ticket, and puts
/// nobody out, though its ticket would stand first: the look comes behind
/// a ticket's filing alone. The cap is one ticket here, and a request of a
/// band with no right holds it.
#[test]
fn an_arrival_that_the_cap_refuses_puts_nobody_out() {
    let engine = engine_of_two(1);
    let members = PublishedList::new(pool(2));
    let place = |priority: i32| {
        let request = request(priority, 0, None, WorkerLists::Single(members.lent()));
        engine.preemptible(|| engine.place(&request))
    };
    let fitted: Vec<_> = (0..2).map(|_| place(-100)).collect();
    let (waits, _) = place(-100);
    assert!(
        matches!(waits.map(|_| ()), Err(Unplaced::Held(_))),
        "the cap's one ticket"
    );
    let (refused, _) = place(-5);
    let refused = refused.map(|_| ()).expect_err("the cap is reached");
    assert!(
        matches!(refused.refusal(), Some(Refusal::Full { .. })),
        "{refused:?}"
    );
    assert_eq!(
        counted_out(engine),
        None,
        "an arrival that takes no ticket puts nobody out"
    );
    for (_, wait) in &fitted {
        let wait = wait.as_ref().expect("listed");
        assert!(put_out(wait).is_none());
    }
    drop(fitted);
}

/// The engine of an admission over a pair's two pools, under entries that
/// may put a request out ([`putting_out`]): each prefill counts `prefills`
/// requests and each decode `decodes`, over two workers a side.
fn engine_of_pairs(prefills: u32, decodes: u32) -> &'static InProcess {
    let load_limits = json!([
        { "pool": "prefill", "used": { "sent.requests": 1 }, "capacity": prefills },
        { "pool": "decode", "used": { "sent.requests": 1 }, "capacity": decodes },
    ]);
    let presets = PolicySpec::pair_presets("round_robin", "round_robin").expect("presets");
    hosted(&putting_out(holding(presets, 1, load_limits, 8)))
}

/// A pair is listed once, by the part it books on both its pools, and it is
/// put out whole. An arrival that lacks room on the prefills' load limit
/// puts the pair placed last out. The pair's wait is one: its host ends the
/// request whole, and that end hands the room to the arrival's ticket.
#[tokio::test]
async fn a_pair_is_listed_once_and_put_out_whole() {
    // Two prefills of one send each, and two decodes of four.
    let engine = engine_of_pairs(1, 4);
    let sides = Sides::two();
    let place = |priority: i32, ticket: Option<Ticket>| {
        let request = request(priority, 0, ticket, WorkerLists::Pair(sides.lists()));
        engine.preemptible(|| engine.place(&request))
    };
    let (first, first_wait) = place(-100, None);
    let (second, second_wait) = place(-100, None);
    let (first, second) = (first.expect("room"), second.expect("room"));
    let first_wait = first_wait.expect("a pair under the entry is listed");
    let second_wait = second_wait.expect("a pair under the entry is listed");
    assert_eq!(held(engine), (vec![2.0, 2.0], 2));

    let (arrival, _) = place(-5, None);
    let Err(Unplaced::Held(ticket)) = arrival.map(|_| ()) else {
        panic!("the prefills' load limit is full: the arrival takes a ticket");
    };
    assert!(
        put_out(&first_wait).is_none(),
        "the pair placed first stands"
    );
    assert!(
        put_out(&second_wait).is_some(),
        "the pair placed last is put out"
    );
    assert_eq!(counted_out(engine), Some(1), "one pair, counted once");
    assert_eq!(
        held(engine),
        (vec![2.0, 2.0], 2),
        "its part stands on both pools until its host ends it"
    );

    drop(second);
    drop(second_wait);
    assert_eq!(engine.turn(ticket).await, Turn::Now);
    let (placed, _) = place(-5, Some(ticket));
    let placed = placed.expect("its turn came");
    drop((first, placed, first_wait));
}

/// The part a pair is listed by answers for either of its pools: an arrival
/// that lacks room on the decodes' load limit alone puts the pair placed
/// last out too.
#[test]
fn a_listed_pair_answers_for_a_lack_on_its_decodes_pool() {
    // Two prefills of four sends each, and two decodes of one.
    let engine = engine_of_pairs(4, 1);
    let sides = Sides::two();
    let place = |priority: i32| {
        let request = request(priority, 0, None, WorkerLists::Pair(sides.lists()));
        engine.preemptible(|| engine.place(&request))
    };
    let fitted: Vec<_> = (0..2).map(|_| place(-100)).collect();
    let (arrival, _) = place(-5);
    assert!(matches!(arrival.map(|_| ()), Err(Unplaced::Held(_))));
    let waits = fitted
        .iter()
        .map(|(_, wait)| wait.as_ref().expect("listed"));
    let out: Vec<_> = waits.map(|wait| put_out(wait).is_some()).collect();
    assert_eq!(out, [false, true], "the pair placed last is put out");
    assert_eq!(counted_out(engine), Some(1));
    drop(fitted);
}

/// The word acts under `enforce` alone. Under `count-only` every request is
/// placed: none is listed, nobody is put out, and no pair of bands is told.
#[test]
fn under_count_only_the_word_lists_no_request() {
    let load_limits = json!([{ "used": { "sent.requests": 1 }, "capacity": 1 }]);
    let mut document = putting_out(holding(stock("round_robin"), 1, load_limits, 4));
    let batch = document.admissions.get_mut("batch");
    let batch = batch.expect("the admission");
    batch.mode = serde_json::from_value(json!("count-only")).expect("a mode");
    let engine = hosted(&document);
    let members = PublishedList::new(pool(2));
    let request = request(-100, 0, None, WorkerLists::Single(members.lent()));
    let (placed, wait) = engine.preemptible(|| engine.place(&request));
    placed.expect("every request is placed");
    assert!(wait.is_none());
    assert_eq!(counted_out(engine), None);
}

/// A host that asks a controller hears no load report: a load limit that
/// reads one counts no worker there, and holds no request that states no
/// ticket. So it is under entries that may put a request out: an arrival
/// that does not fit there goes on with no ticket, and puts nobody out.
#[cfg(feature = "follower")]
#[test]
fn an_arrival_is_held_under_no_load_limit_whose_report_its_host_never_hears() {
    let load_limits = json!([
        { "used": { "load.queued": 1, "sent.requests": 1 }, "capacity": 1 },
    ]);
    let mut document = putting_out(holding(stock("round_robin"), 1, load_limits, 4));
    // A spec whose load limit reads a report states a report's oldest age.
    document.view.max_report_age_ms = Some(15_000);
    let engine = hosted(&document);
    engine.asks_a_controller();
    let members = PublishedList::new(pool(2));
    for priority in [-100, -5] {
        let request = request(priority, 0, None, WorkerLists::Single(members.lent()));
        let (placed, wait) = engine.preemptible(|| engine.place(&request));
        let _placed = placed.expect("no load limit holds it: its host hears no report");
        assert!(
            wait.is_none(),
            "a request that booked no part stands listed nowhere"
        );
    }
    assert_eq!(counted_out(engine), None);
}
