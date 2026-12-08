//! `smallest-first`: where room opens, the smallest ticket of a band that
//! fits goes, and a tie goes to the earlier one.
//!
//! A ticket's size is the number that its admission's load limits book it
//! by ([`size`]): its tokens left to prefill where a load limit reads them,
//! and else its prompt's tokens. The ticket's part states that number from
//! its filing. So the order reads no new fact of a request, and a ticket's
//! record keeps nothing for it.
//!
//! The order of arrival stays the one truth of the bands, the caps and the
//! count, and a starved ticket is found there. A second order holds the
//! tickets that wait under the word, by size ([`BySize`]): a filing puts
//! its ticket into both, and a ticket that leaves the first one leaves the
//! second too. A pass reads a band's smallest tickets from it, 32 at a
//! read ([`SmallestFirst`]).

use std::{cmp::Reverse, collections::BTreeSet};

use rustc_hash::FxHashMap;

use super::{
    order::{Asks, Chooses, Key, Look, Order, REACH},
    Room, Ticket,
};
use crate::engine::framework::admission::Part;

/// The size of a ticket whose part is `part`: its tokens left to prefill
/// where the part states them, and else its prompt's tokens.
///
/// Load limits that read the tokens left to prefill state them in every
/// part they size, over a floor above zero, and a part of any other load
/// limits states none. So this is the number that the part's own load
/// limits book it by ([`Left`](super::Left)), read off the part alone: a
/// ticket kept across a pushed document keeps the size of its filing.
#[inline]
pub(super) const fn size(part: Part) -> u32 {
    if part.uncached == 0 {
        part.tokens
    } else {
        part.uncached
    }
}

/// A model's waiting tickets under `smallest-first`: the band from the
/// highest, then the ticket's size, then its number. So a band's tickets
/// stand from the smallest up, and those of one size by arrival.
#[derive(Debug, Default)]
pub(super) struct BySize(BTreeSet<(Reverse<i32>, u32, u64)>);

impl BySize {
    /// Files the ticket `id` of `band`, whose part is `part`: one insert,
    /// beside the ticket's place in the order of arrival.
    pub(super) fn joins(&mut self, band: i32, part: Part, id: u64) {
        self.0.insert((Reverse(band), size(part), id));
    }

    /// The ticket of `key` leaves the order of arrival, and this one too
    /// where it waits here: `ticket` is its record, where the file holds
    /// one ([`Self::taken_out`]).
    ///
    /// In line: one test of whether any ticket waits by size, which is all
    /// that a ticket of any other order pays. The rest stands out of line
    /// and is handed the key's two words behind the test, so no word of
    /// its call is laid ahead of it. Its callers ask it ahead of the
    /// removal from the order of arrival: nothing is kept across that
    /// call for it.
    #[inline(always)]
    pub(super) fn leaves(&mut self, key: &Key, ticket: Option<&Ticket>) {
        if !self.0.is_empty() {
            self.taken_out(key.0, key.1, ticket);
        }
    }

    /// The first ticket of `arrivals` leaves, as [`Self::leaves`] takes
    /// one: asked ahead of its removal there. `tickets` is the file's
    /// records, which hold the ticket's own where the file holds one.
    ///
    /// The key is read where it stands, out of line, behind the same one
    /// test. A read of the key that the removal returns, even behind a
    /// test, made every removal of the order of arrival write its key
    /// out: 8 instructions a removal under every order, counted with
    /// Callgrind. The record is read there too, by the key's number: one
    /// lookup, and only where a ticket waits by size.
    #[inline(always)]
    pub(super) fn leaves_first(
        &mut self,
        arrivals: &BTreeSet<Key>,
        tickets: &FxHashMap<u64, Ticket>,
    ) {
        if !self.0.is_empty() {
            self.first_taken_out(arrivals, tickets);
        }
    }

    /// Takes the first ticket of `arrivals` out, by its record in
    /// `tickets` ([`Self::taken_out`]).
    #[cold]
    #[inline(never)]
    fn first_taken_out(&mut self, arrivals: &BTreeSet<Key>, tickets: &FxHashMap<u64, Ticket>) {
        if let Some(&(band, id)) = arrivals.first() {
            self.taken_out(band, id, tickets.get(&id));
        }
    }

    /// Takes the ticket `id` of `band` out: by the size that its record's
    /// part states, the one it was filed under. Where the file holds no
    /// record of it, and so no size, the ticket goes by its number: a walk
    /// of its band's tickets, from the smallest up. A ticket that waits
    /// under another order is not here, and nothing is taken.
    #[cold]
    #[inline(never)]
    fn taken_out(&mut self, band: Reverse<i32>, id: u64, ticket: Option<&Ticket>) {
        let key = match ticket {
            Some(ticket) => Some((band, size(ticket.part), id)),
            None => {
                let smallest = (band, u32::MIN, u64::MIN);
                let of_band = self.0.range(smallest..).take_while(|key| key.0 == band);
                of_band.copied().find(|key| key.2 == id)
            }
        };
        if let Some(key) = key {
            self.0.remove(&key);
        }
    }

    /// Whether no ticket waits under the word.
    #[inline(always)]
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Files the tickets of `waiting` again, where a later document is put
    /// in force: every ticket that waits still, by its band and its number,
    /// in the order of arrival. One whose band `by_size` names stands here
    /// from then on, under the part that `part` gives for its number, and
    /// no other does: a ticket that was filed under another order is read
    /// by its size too, and a band that left the word keeps none here.
    pub(super) fn filed_again(
        &mut self,
        waiting: impl Iterator<Item = (i32, u64)>,
        by_size: impl Fn(i32) -> bool,
        part: impl Fn(u64) -> Option<Part>,
    ) {
        self.0.clear();
        for (band, id) in waiting {
            if let Some(part) = part(id).filter(|_| by_size(band)) {
                self.joins(band, part, id);
            }
        }
    }

    /// Reads the numbers of the band's smallest tickets into `reach`, from
    /// the smallest up, and answers how many it read: the band's reach, 32
    /// at the most ([`REACH`]). Written where the pass keeps them: a read
    /// copies no list. One search finds the band's smallest ticket, and the
    /// read goes on from it while the band lasts: no search finds its end.
    fn read(&self, band: i32, reach: &mut [u64; REACH]) -> usize {
        let smallest = (Reverse(band), u32::MIN, u64::MIN);
        let mut held = 0;
        for (kept, &(of, _, id)) in reach.iter_mut().zip(self.0.range(smallest..)) {
            if of != Reverse(band) {
                break;
            }
            *kept = id;
            held += 1;
        }
        held
    }
}

/// One pass of `smallest-first`: the numbers of the band's smallest
/// tickets from the smallest up, as they stood ahead of the read's turns,
/// and how many the read holds, 32 at the most ([`REACH`]). Then how far
/// the pass stands in them, how many of them took their turns, and the
/// part and the pools of the ticket that the pass last found too large.
pub(super) struct SmallestFirst {
    reach: [u64; REACH],
    held: usize,
    at: usize,
    gave: usize,
    too_large: Option<(Part, u8)>,
}

impl Chooses for SmallestFirst {
    /// The order gives every turn of its band: the smallest ticket that
    /// fits goes ahead of the band's earliest one. Behind the pass the
    /// turn's own rows try the band's earliest ticket, as they try an
    /// order's first ticket under every order.
    const EVERY_TURN: bool = true;

    #[inline(always)]
    fn start(order: &Order, band: i32) -> Self {
        let mut reach = [0; REACH];
        let held = order.by_size().read(band, &mut reach);
        Self {
            reach,
            held,
            at: 0,
            gave: 0,
            too_large: None,
        }
    }

    /// The next ticket of the reach whose part would fit: a look at each
    /// one's part ([`Room::candidate`]), which writes no sum. So the
    /// smallest ticket that fits goes first, and then the next one, while
    /// room lasts.
    ///
    /// A ticket that states the part of the one the pass last found too
    /// large, on the same pools, gets no look. The same part gets the same
    /// answer, since the pass's turns only take room: a band of like
    /// tickets none of which fits costs one look. Only the same part is
    /// passed over. A part over a load limit's whole ceiling fits by a
    /// rule of its own, so a larger part may fit where a smaller one does
    /// not.
    ///
    /// A pass is read again while a ticket took its turn: where a reach of
    /// 32 is read out and one of its tickets went, the band's smallest that
    /// wait then are read. So a ticket behind the first 32 comes into
    /// reach as tickets ahead of it go. The tickets that stayed stand
    /// first in that read, in their order: a pass takes tickets out and
    /// files none. Each of them got its answer in this pass, so the read
    /// goes on behind them. A read that gave no turn ends the pass: it
    /// takes 32 looks at the most, and one more for each ticket that took
    /// its turn. A read of fewer than 32 ends it too, with no second read:
    /// it held every ticket of the band that waits, and each got its
    /// answer. No look reads a clock: the pass asked the band's earliest
    /// ticket its age ahead of the order.
    #[inline(always)]
    fn next<'t>(
        &mut self,
        order: &Order,
        tickets: &'t mut FxHashMap<u64, Ticket>,
        room: &dyn Room,
        (band, ..): Asks,
    ) -> Look<'t> {
        let id = loop {
            let read = self.reach.get(self.at).filter(|_| self.at < self.held);
            if let Some(&id) = read {
                break id;
            }
            if self.gave == 0 || self.held < REACH {
                return Look::End;
            }
            // The next read goes on behind the tickets that stayed, and
            // what the pass found too large stays so.
            self.held = order.by_size().read(band, &mut self.reach);
            self.at = self.at.saturating_sub(self.gave);
            self.gave = 0;
        };
        self.at += 1;
        let Some(ticket) = tickets.get_mut(&id) else {
            return Look::Past;
        };
        let stated = Some((ticket.part, ticket.pools));
        if stated == self.too_large {
            return Look::Past;
        }
        // Each is judged under its band's own ceiling, as its turn would
        // judge it.
        if room.candidate(ticket.part, ticket.pools, band) {
            Look::Take((Reverse(band), id), ticket)
        } else {
            self.too_large = stated;
            Look::Past
        }
    }

    /// A ticket that took its turn has a reach of 32 read again behind it.
    #[inline(always)]
    fn went(&mut self, _: &mut Order, _: Key, booked: bool) {
        self.gave += usize::from(booked);
    }
}
