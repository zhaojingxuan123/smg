//! One model's waiting tickets in their order, and what the order of a
//! band (its queue's `order`) answers the band's pass.
//!
//! [`Order`] keeps the tickets by band and arrival: every order's one
//! truth of the bands, the cap and the count. A band whose entry says an
//! order other than `fifo` has a pass ([`super::File::pass`]). The pass
//! asks the band's order for the band's next ticket ([`Chooses::next`]),
//! books its part, and gives it its turn where the part books. One type
//! an order answers, each in a file of its own.

use std::{
    cmp::Reverse,
    collections::{btree_set::Range, BTreeSet},
    ops::RangeBounds,
    time::{Duration, Instant},
};

use rustc_hash::FxHashMap;

use super::{smallest_first::BySize, Asked, Room, Stands, Ticket};
use crate::engine::framework::admission::Part;

/// A waiting ticket's place in its model's order: its band, the higher
/// first, then its number.
pub(super) type Key = (Reverse<i32>, u64);

/// The most tickets of one band that one pass reads: an order's reach.
pub(super) const REACH: usize = 32;

/// What a pass asks its order with: the band, the pass's one instant, and
/// the age at which a ticket of the band's entry is starved.
pub(super) type Asks = (i32, Instant, Duration);

/// One model's waiting tickets of one admission: the higher band first,
/// then the lower number.
///
/// A ticket joins at its filing ([`Self::join`]). It leaves at its turn,
/// or where it leaves the file ([`Self::leave`], [`Self::leave_first`]).
/// A pushed document and the file's close take out every ticket that
/// waits no more ([`Self::keep_waiting`]). There is no other way in or
/// out. Each one is handed the request, the ticket's record, or the
/// file's records. All but [`Self::leave_first`] come through
/// [`Self::joined`] or [`Self::left`]: each of the three checks its record
/// in a debug build and runs nothing else.
///
/// `smallest-first` keeps a second order here ([`BySize`]). A ticket of
/// such a band is filed by its size behind its join, under the same hold
/// of the file's lock ([`Self::sized`]): a filing under a document whose
/// entries all say `fifo` reads nothing for it. A ticket of any other
/// order pays one test where it leaves: whether a ticket waits by size.
/// Behind that test a ticket leaves out of line, by rows that take it out
/// of the second order too ([`Self::leave_sized`],
/// [`Self::leave_first_sized`]): the two orders stand in step so.
#[derive(Debug, Default)]
pub(super) struct Order {
    /// The tickets by band and arrival.
    arrivals: BTreeSet<Key>,
    /// The tickets that wait under `smallest-first`, by band and size:
    /// none under any other order.
    by_size: BySize,
}

impl Order {
    /// Whether `ticket` can be the record of the ticket of `key`: it
    /// stands in the key's band. No record says nothing against it.
    #[inline(always)]
    fn own(key: &Key, ticket: Option<&Ticket>) -> bool {
        ticket.is_none_or(|ticket| key.0 == Reverse(ticket.band))
    }

    /// Every way into the order comes here: the ticket of `key` joined,
    /// and `asked` is the request that filed it.
    #[inline(always)]
    fn joined(key: &Key, asked: &Asked<'_>) {
        debug_assert_eq!(key.0, Reverse(asked.band), "another band's request");
    }

    /// Every way out of the order comes here: the ticket of `key` left,
    /// and `ticket` is its record, where the file holds one.
    #[inline(always)]
    fn left(key: &Key, ticket: Option<&Ticket>) {
        debug_assert!(Self::own(key, ticket), "another band's record");
    }

    /// The ticket of `key` joins the order: `asked` is the request that
    /// files it.
    #[inline(always)]
    pub(super) fn join(&mut self, key: Key, asked: &Asked<'_>) {
        Self::joined(&key, asked);
        self.arrivals.insert(key);
    }

    /// The ticket of `key` leaves the order: `ticket` is its record. Where
    /// a ticket waits by size it leaves out of line
    /// ([`Self::leave_sized`]).
    #[inline(always)]
    pub(super) fn leave(&mut self, key: &Key, ticket: &Ticket) {
        if !self.by_size.is_empty() {
            return self.leave_sized(key, ticket);
        }
        self.arrivals.remove(key);
        Self::left(key, Some(ticket));
    }

    /// [`Self::leave`] in an order that keeps tickets by size: the ticket
    /// leaves the second order too ([`BySize::taken_out`]).
    #[cold]
    #[inline(never)]
    fn leave_sized(&mut self, key: &Key, ticket: &Ticket) {
        self.by_size.taken_out(key.0, key.1, Some(ticket));
        self.arrivals.remove(key);
        Self::left(key, Some(ticket));
    }

    /// The order's first ticket leaves it: `tickets` is the file's
    /// records, which hold the ticket's own where the file holds one.
    ///
    /// The key that leaves is read off the removal. A use of it in every
    /// build changed how the compiler lays the loop of a turn, and each
    /// turn paid five instructions, counted with Callgrind. So the record
    /// is checked here, in a debug build alone, as [`Self::left`] checks
    /// it. Where a ticket waits by size the first ticket leaves out of
    /// line ([`Self::leave_first_sized`]): a turn of any other order pays
    /// one test for that.
    #[inline(always)]
    pub(super) fn leave_first(&mut self, tickets: &FxHashMap<u64, Ticket>) {
        if !self.by_size.is_empty() {
            return self.leave_first_sized(tickets);
        }
        let first = self.arrivals.pop_first();
        debug_assert!(
            first.is_none_or(|key| Self::own(&key, tickets.get(&key.1))),
            "another band's record"
        );
    }

    /// [`Self::leave_first`] in an order that keeps tickets by size: the
    /// first ticket leaves the second order too, by the size that its
    /// record in `tickets` states ([`BySize::taken_out`]). One lookup
    /// finds that record, by the key's number.
    ///
    /// The key is read where it stands, ahead of the removal. A read of
    /// the key that the removal returns, even behind a test, made every
    /// removal of the order of arrival write its key out: 8 instructions
    /// a removal under every order, counted with Callgrind.
    #[cold]
    #[inline(never)]
    fn leave_first_sized(&mut self, tickets: &FxHashMap<u64, Ticket>) {
        let Some(&key) = self.arrivals.first() else {
            return;
        };
        let ticket = tickets.get(&key.1);
        self.by_size.taken_out(key.0, key.1, ticket);
        self.arrivals.pop_first();
        Self::left(&key, ticket);
    }

    /// Only the tickets that wait still stay, by their records in
    /// `tickets`: the pass of a pushed document, and of the file's close.
    /// Each ticket that goes leaves with its record, where the file holds
    /// one, as by [`Self::leave`]. Answers how many went.
    pub(super) fn keep_waiting(&mut self, tickets: &FxHashMap<u64, Ticket>) -> usize {
        let before = self.arrivals.len();
        let by_size = &mut self.by_size;
        self.arrivals.retain(|key| {
            let ticket = tickets.get(&key.1);
            let waits = ticket.is_some_and(|ticket| ticket.stands == Stands::Waiting);
            if !waits {
                Self::left(key, ticket);
                if !by_size.is_empty() {
                    by_size.taken_out(key.0, key.1, ticket);
                }
            }
            waits
        });
        before - self.arrivals.len()
    }

    /// The ticket of `key`, whose part is `part`, is filed by its size
    /// too: its band's entry says `smallest-first`. Under the hold of the
    /// file's lock that joined it, so it waits here.
    pub(super) fn sized(&mut self, key: Key, part: Part) {
        debug_assert!(self.arrivals.contains(&key), "it joined under this hold");
        self.by_size.joins(key.0 .0, part, key.1);
    }

    /// Files the waiting tickets by size again, under a later document:
    /// those whose band `by_size` names, each under the part that `part`
    /// gives for its number, and no other ([`BySize::filed_again`]).
    pub(super) fn sized_again(
        &mut self,
        by_size: impl Fn(i32) -> bool,
        part: impl Fn(u64) -> Option<Part>,
    ) {
        let waiting = self.arrivals.iter().map(|&(Reverse(band), id)| (band, id));
        self.by_size.filed_again(waiting, by_size, part);
    }

    /// The tickets that wait under `smallest-first`, by band and size.
    #[inline(always)]
    pub(super) fn by_size(&self) -> &BySize {
        &self.by_size
    }

    /// The order's first ticket: the earliest of its highest band.
    #[inline(always)]
    pub(super) fn first(&self) -> Option<&Key> {
        self.arrivals.first()
    }

    /// The order's last ticket: the latest of its lowest band. Its band
    /// says whether a band is the order's last, with no search.
    #[inline(always)]
    pub(super) fn last(&self) -> Option<&Key> {
        self.arrivals.last()
    }

    /// Whether no ticket waits.
    #[inline(always)]
    pub(super) fn is_empty(&self) -> bool {
        self.arrivals.is_empty()
    }

    /// The tickets of `run`, in the order.
    #[inline(always)]
    pub(super) fn range(&self, run: impl RangeBounds<Key>) -> Range<'_, Key> {
        self.arrivals.range(run)
    }
}

/// One look of a pass: what an order answers where the pass asks it for
/// its band's next ticket ([`Chooses::next`]).
pub(super) enum Look<'t> {
    /// The next ticket to try, by its key: the pass books its part, and
    /// the ticket takes its turn where the part books.
    Take(Key, &'t mut Ticket),
    /// No ticket by this look: the pass asks again.
    Past,
    /// The pass is over.
    End,
}

/// The order of one band's tickets (its queue's `order`), over one pass: the
/// one thing that the pass asks ([`super::File::pass`]). One type an
/// order, which keeps where its pass stands.
pub(super) trait Chooses: Sized {
    /// Whether the order gives every turn of its band, the earliest
    /// ticket's too: what the entries say of its word
    /// ([`BandTerms::every_turn`](crate::engine::framework::admission::BandTerms::every_turn)).
    /// The pass of such an order goes ahead of the earliest ticket's own
    /// turn, and asks that ticket its age first. While it is starved the
    /// band is `fifo`, and the order is asked nothing.
    const EVERY_TURN: bool;

    /// Where a pass over `band` of `order` starts. It is read ahead of
    /// the pass's turns: a turn takes its key out of the order.
    fn start(order: &Order, band: i32) -> Self;

    /// The band's next ticket by the order: one look. The order reads the
    /// ticket in `tickets` and hands it back in hand, so a look is one
    /// lookup. A look writes no sum: the pass's booking judges again.
    ///
    /// Each look consumes at least one ticket of the order's reach,
    /// whatever it answers: the pass asks again behind every answer but
    /// [`Look::End`], with no bound of its own, under the file's lock.
    fn next<'t>(
        &mut self,
        order: &Order,
        tickets: &'t mut FxHashMap<u64, Ticket>,
        room: &dyn Room,
        asks: Asks,
    ) -> Look<'t>;

    /// Hears what became of the ticket of `key`, the last one the order
    /// gave: whether its part booked, and its turn came. An order whose
    /// next look stands past that ticket either way needs no word of it.
    fn went(&mut self, _order: &mut Order, _key: Key, _booked: bool) {}
}
