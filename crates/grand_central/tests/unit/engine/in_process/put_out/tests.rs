//! A host's side of a request that an arrival may put out: the refusal
//! its wait ends with, and the word a placing call keeps for its thread.
//! The cases of a whole engine stand with the hold's
//! (`hold/put_out.rs`).

use std::num::NonZeroU16;

use super::*;
use crate::engine::in_process::unplaced::Refusal;

#[test]
fn the_shed_of_a_request_put_out_reads_as_its_own_kind() {
    let shed = Unplaced::Shed {
        reason: ShedReason::Saturated,
        emptied_by: ADMISSION_PREEMPTED,
        retry_after_secs: 1,
        side: None,
    };
    let retry_after = NonZeroU16::new(1);
    assert_eq!(shed.refusal(), Some(Refusal::Preempted { retry_after }));
}

/// A host keeps the wait beside its request, and may wait on one task and
/// say the first byte on another: the value crosses threads, and borrows
/// nothing of the request.
#[test]
fn the_wait_crosses_threads_and_borrows_nothing() {
    fn crosses<T: Send + Sync + 'static>() {}
    crosses::<Preemptible>();
}

#[test]
fn the_word_of_a_consent_ends_with_its_call() {
    assert_eq!(WORD.get(), NONE);
    let consent = Consent::given();
    assert_eq!(WORD.get(), CONSENTS);
    assert!(consent.left().is_none(), "the step left no request");
    assert_eq!(WORD.get(), NONE);
}

#[test]
fn a_call_that_unwinds_clears_its_word() {
    let unwound = std::panic::catch_unwind(|| {
        let _consent = Consent::given();
        panic!("the placing call unwinds");
    });
    assert!(unwound.is_err());
    assert_eq!(WORD.get(), NONE);
}
