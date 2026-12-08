//! A host's side of a request that an arrival may put out
//! (`can_preempt`): the placing call that takes the wait
//! ([`InProcess::preemptible`]), and the wait ([`Preemptible`]).
//!
//! An admission whose entries of `bands` state the right keeps a list of
//! the requests it placed
//! ([`List`](crate::engine::framework::admission::put_out::List)). A
//! request is listed only by its host's word: a host that never takes the
//! wait has no request put out. The word is the call itself, so a
//! placement holds no byte of it, and a request that no admission holds
//! runs none of this.
//!
//! The admission step sits deep inside the placing call, and hands
//! nothing back beside its answer. So the calling thread keeps the word
//! across the call: the entry says that its host consents, the step
//! leaves the request it passed ([`offer`]), and the entry lists that
//! request where the call placed it.

use std::{
    cell::{Cell, RefCell},
    fmt,
    future::poll_fn,
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

use super::{document, unplaced::Unplaced, InProcess};
use crate::{
    engine::{
        decision::{ShedReason, ADMISSION_PREEMPTED},
        framework::admission::{put_out::Listed, LoadLimits, Part},
    },
    tracking::placement::Placement,
};

/// The calling thread's placing call takes no wait.
const NONE: u8 = 0;
/// The host of the calling thread's placing call takes the wait.
const CONSENTS: u8 = 1;
/// It does, and the admission step left a request ([`OFFERED`]).
const LEFT: u8 = 2;

thread_local! {
    /// Whether the host of the placing call that the calling thread runs
    /// takes the wait, and whether the step left a request for it. A
    /// thread that runs no such call reads [`NONE`].
    static WORD: Cell<u8> = const { Cell::new(NONE) };
    /// The request that the admission step passed inside that call
    /// ([`offer`]), until the entry takes it.
    static OFFERED: RefCell<Option<Offer>> = const { RefCell::new(None) };
}

/// A request that its admission passed, as the step leaves it for the
/// entry: the load limits that list it, its part with the pools that part
/// books, and its band.
struct Offer {
    room: Arc<LoadLimits>,
    part: Part,
    pools: u8,
    band: i32,
}

/// Leaves a request of `band` that `load_limits` passed for the entry that
/// the calling thread runs its placing call through: its part `part` books
/// the pools `pools`. Nothing is left where the thread runs no such call,
/// where the load limits keep no list, or for a band that lies under no
/// entry with the right. The step calls it where a first ask fits, and a
/// ticket where its request takes the turn up.
pub(super) fn offer(load_limits: &LoadLimits, part: Part, pools: u8, band: i32) {
    if WORD.get() == NONE {
        return;
    }
    if !load_limits
        .put_out_list()
        .is_some_and(|list| list.holds(band))
    {
        return;
    }
    let Some(room) = load_limits.listing() else {
        return;
    };
    let offer = Offer {
        room,
        part,
        pools,
        band,
    };
    OFFERED.with_borrow_mut(|left| *left = Some(offer));
    WORD.set(LEFT);
}

/// The word of a host that takes the wait, for as long as its placing call
/// runs: the thread's word is cleared where the value drops, at the call's
/// end and where the call unwinds.
struct Consent;

impl Consent {
    fn given() -> Self {
        WORD.set(CONSENTS);
        Self
    }

    /// Ends the word at the call's end: the request that the step left
    /// inside the call, if it left one.
    fn left(self) -> Option<Offer> {
        let left = WORD.get() == LEFT;
        let offer = left.then(|| OFFERED.with_borrow_mut(Option::take));
        drop(self);
        offer.flatten()
    }
}

impl Drop for Consent {
    fn drop(&mut self) {
        // A call that unwound behind the step's word leaves its request
        // here: no later call of the thread lists it.
        if WORD.replace(NONE) == LEFT {
            drop(OFFERED.with_borrow_mut(Option::take));
        }
    }
}

/// A placed request that an arrival may put out, as its host holds it.
///
/// The host keeps the value beside the request. It tells the engine the
/// first byte of the answer ([`Self::first_byte`]), and waits for the
/// request being put out ([`Self::preempted`]). Until the first byte the
/// engine reads the request as one that sent none.
///
/// Dropping the value takes the request off the list. Where the request
/// was put out, the drop hands its room to the tickets that wait, in that
/// call: so the host ends the placement first, and lets this value go
/// behind it. A value let go ahead of the placement's end finds the
/// request's part still booked, and hands nothing on then: the room is
/// owed, and the engine's upkeep hands it on at its next pass behind the
/// request's end, within the second.
#[must_use = "dropping the wait takes the request off the list of those an arrival may put out"]
pub struct Preemptible {
    engine: &'static InProcess,
    room: Arc<LoadLimits>,
    listed: Arc<Listed>,
}

impl fmt::Debug for Preemptible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Preemptible");
        shown.field("listed", &self.listed).finish_non_exhaustive()
    }
}

impl Preemptible {
    /// The first byte of the request's answer is about to go: `true` where
    /// it may go. From then on no arrival puts the request out. `false`
    /// where an arrival put the request out first: its host sends no byte,
    /// and answers by what [`Self::preempted`] ends with.
    ///
    /// One compare-and-swap against the engine's own decides, so exactly
    /// one of the two wins. A host that asks again reads the same answer.
    #[must_use]
    pub fn first_byte(&self) -> bool {
        let list = self.room.put_out_list();
        list.is_none_or(|list| list.first_byte(&self.listed))
    }

    /// Ends where an arrival puts the request out, with the refusal its
    /// host answers by: the kind
    /// [`Refusal::Preempted`](super::unplaced::Refusal::Preempted), under a
    /// retry hint of one second. The host ends its call to the worker, as
    /// it ends any request it gives up, and ends the placement.
    ///
    /// It never ends for a request whose first byte went, or that ended:
    /// its host selects it beside the request's own work.
    pub async fn preempted(&self) -> Unplaced {
        poll_fn(|cx| self.listed.poll_put_out(cx)).await;
        Unplaced::Shed {
            reason: ShedReason::Saturated,
            emptied_by: ADMISSION_PREEMPTED,
            retry_after_secs: 1,
            side: None,
        }
    }
}

impl Drop for Preemptible {
    fn drop(&mut self) {
        let Some(list) = self.room.put_out_list() else {
            return;
        };
        if list.ended(&self.listed) {
            let order = (list.model(), self.listed.pools());
            let rooms = self.engine.in_force();
            let tickets = &self.engine.tickets;
            if !tickets.handed(&self.room, order, &*rooms, Instant::now()) {
                // No ticket took the room in this call: the request's part
                // may still stand booked. The upkeep hands the room on.
                list.owe();
            }
        }
    }
}

impl InProcess {
    /// Runs `placing`, one placing call of this engine on the calling
    /// thread, for a host that takes the wait for its request being put
    /// out: the call's answer, and that wait where the engine listed the
    /// request.
    ///
    /// An entry of an admission's `bands` may give its bands the right to
    /// put one placed request of a lower band out, where that request has
    /// sent no byte of its answer (`can_preempt`). Calling through this
    /// entry is the host's consent: a request placed by any other call is
    /// never put out.
    ///
    /// The wait is `None` for a request that the call did not place, and
    /// for one that nobody may put out: no admission of the spec in force
    /// holds its band, its admission's entries state no such right, or no
    /// entry with the right lies over its band. A host that reads `None`
    /// owes no word of the request's first byte.
    ///
    /// `placing` makes its placing call on the thread that runs it, and
    /// hands the answer back: the engine reads the word of the consent
    /// across that call.
    ///
    /// Under a spec whose admissions state no such right the entry is the
    /// plain call behind one load: the thread keeps no word. A host calls
    /// through it for every request, and asks nothing of the spec first.
    pub fn preemptible<'a>(
        &'static self,
        placing: impl FnOnce() -> Result<Placement<'a>, Unplaced>,
    ) -> (Result<Placement<'a>, Unplaced>, Option<Preemptible>) {
        if !document::puts_out_of(self.words.load(Ordering::Acquire)) {
            return (placing(), None);
        }
        let consent = Consent::given();
        let placed = placing();
        let left = consent.left();
        // A request that the step passed and the call then did not place
        // is listed nowhere.
        let wait = left.filter(|_| placed.is_ok()).and_then(|offer| {
            let list = offer.room.put_out_list()?;
            let listed = list.list(offer.part, offer.pools, offer.band)?;
            Some(Preemptible {
                engine: self,
                room: offer.room,
                listed,
            })
        });
        (placed, wait)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/engine/in_process/put_out/tests.rs"]
mod tests;
