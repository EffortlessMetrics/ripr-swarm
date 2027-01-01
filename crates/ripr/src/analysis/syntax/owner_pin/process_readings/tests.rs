#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::super::{TRUSTED_MACRO_NAMES, owner_pin_assertions_with_matches};
use super::*;
use std::cell::Cell;

const PLAIN: &str = "#[test]\nfn pins() {\n    assert_eq!(value(), 3);\n}\n";
const GATED: &str = "#[cfg(feature = \"extra\")]\n#[test]\nfn gated() {\n    assert_eq!(value(), 3);\n}\n\n#[test]\n#[should_panic]\nfn sole() {\n    assert!(matches!(value(), 3));\n}\n";
const WRAPPED: &str = "macro_rules! check {\n    ($a:expr, $b:expr) => {\n        assert_eq!($a, $b)\n    };\n}\n\nmod inner;\n\n#[test]\nfn wrapped() {\n    check!(value(), 3);\n    std::process::exit(0);\n}\n";

/// One reading's arguments besides the text.
type Variant<'a> = (&'a [&'a str], bool, &'a Option<BTreeSet<String>>);

fn fresh(
    source: &str,
    trusted: &[&str],
    matches_context: bool,
    features: Option<&BTreeSet<String>>,
) -> OwnerPinAssertions {
    owner_pin_assertions_with_matches(source, trusted, matches_context, features, &[], true)
}

/// The memo's reading with a count of the fresh readings it paid for.
fn memoized(
    memo: &ProcessReadings,
    reads: &Cell<usize>,
    source: &str,
    trusted: &[&str],
    matches_context: bool,
    features: Option<&BTreeSet<String>>,
) -> Arc<OwnerPinAssertions> {
    memo.reading(source, trusted, matches_context, features, &[], || {
        reads.set(reads.get() + 1);
        fresh(source, trusted, matches_context, features)
    })
}

fn shown(reading: &OwnerPinAssertions) -> String {
    format!("{reading:?}")
}

#[test]
fn an_unchanged_text_is_read_once_and_a_changed_text_again() {
    let memo = ProcessReadings::default();
    let reads = Cell::new(0);
    let first = memoized(&memo, &reads, PLAIN, TRUSTED_MACRO_NAMES, false, None);
    let again = memoized(&memo, &reads, PLAIN, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!(reads.get(), 1);
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(
        shown(&first),
        shown(&fresh(PLAIN, TRUSTED_MACRO_NAMES, false, None))
    );
    // One byte differs: a fresh reading, and the earlier text keeps its own.
    let edited = PLAIN.replace("3", "4");
    let changed = memoized(&memo, &reads, &edited, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!(reads.get(), 2);
    assert_eq!(
        shown(&changed),
        shown(&fresh(&edited, TRUSTED_MACRO_NAMES, false, None))
    );
    assert_ne!(shown(&changed), shown(&first));
    let back = memoized(&memo, &reads, PLAIN, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!(reads.get(), 2);
    assert!(Arc::ptr_eq(&first, &back));
}

/// Every argument besides the text is part of the identity: changing one
/// reads again, and each variant keeps the answer a fresh reading gives.
#[test]
fn each_argument_is_part_of_the_identity() {
    let memo = ProcessReadings::default();
    let reads = Cell::new(0);
    let none: Option<BTreeSet<String>> = None;
    let empty = Some(BTreeSet::new());
    let extra = Some(BTreeSet::from(["extra".to_string()]));
    let with_json: Vec<&str> = TRUSTED_MACRO_NAMES
        .iter()
        .copied()
        .chain(["json"])
        .collect();
    let variants: [Variant<'_>; 6] = [
        (TRUSTED_MACRO_NAMES, false, &none),
        (TRUSTED_MACRO_NAMES, true, &none),
        (TRUSTED_MACRO_NAMES, false, &empty),
        (TRUSTED_MACRO_NAMES, false, &extra),
        (&with_json, false, &none),
        (&with_json, true, &extra),
    ];
    for source in [PLAIN, GATED, WRAPPED] {
        let before = reads.get();
        for round in 0..2 {
            for (trusted, matches_context, features) in variants {
                let reading = memoized(
                    &memo,
                    &reads,
                    source,
                    trusted,
                    matches_context,
                    features.as_ref(),
                );
                assert_eq!(
                    shown(&reading),
                    shown(&fresh(source, trusted, matches_context, features.as_ref())),
                    "round {round}: {trusted:?} {matches_context} {features:?}"
                );
            }
        }
        assert_eq!(
            reads.get() - before,
            variants.len(),
            "one reading per variant"
        );
    }
    // Premise: the variants are not all the same reading, so a memo that
    // ignored an argument would have failed above.
    let gated = |features: &Option<BTreeSet<String>>| {
        shown(&fresh(GATED, TRUSTED_MACRO_NAMES, false, features.as_ref()))
    };
    assert_ne!(gated(&none), gated(&extra));
    assert_ne!(
        shown(&fresh(GATED, TRUSTED_MACRO_NAMES, false, None)),
        shown(&fresh(GATED, TRUSTED_MACRO_NAMES, true, None))
    );
}

#[test]
fn the_memo_clears_at_its_limits_and_keeps_answering() {
    let memo = ProcessReadings::with_limits(2, usize::MAX);
    let reads = Cell::new(0);
    for source in [PLAIN, GATED] {
        memoized(&memo, &reads, source, TRUSTED_MACRO_NAMES, false, None);
    }
    assert_eq!((memo.len(), reads.get()), (2, 2));
    let third = memoized(&memo, &reads, WRAPPED, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!((memo.len(), reads.get()), (1, 3));
    assert_eq!(
        shown(&third),
        shown(&fresh(WRAPPED, TRUSTED_MACRO_NAMES, false, None))
    );
    // A dropped reading is read again, never guessed.
    let again = memoized(&memo, &reads, PLAIN, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!(reads.get(), 4);
    assert_eq!(
        shown(&again),
        shown(&fresh(PLAIN, TRUSTED_MACRO_NAMES, false, None))
    );
    // The byte limit charges the reading as well as its text.
    let cost = |source: &str| charge(source, &fresh(source, TRUSTED_MACRO_NAMES, false, None));
    assert!(cost(PLAIN) > PLAIN.len());
    // The counted print is the printed size, byte for byte.
    for source in [PLAIN, GATED, WRAPPED] {
        assert_eq!(
            cost(source),
            source.len() + shown(&fresh(source, TRUSTED_MACRO_NAMES, false, None)).len()
        );
    }
    let bytes = ProcessReadings::with_limits(usize::MAX, cost(PLAIN) + cost(GATED));
    for source in [PLAIN, GATED] {
        memoized(&bytes, &reads, source, TRUSTED_MACRO_NAMES, false, None);
    }
    assert_eq!(bytes.len(), 2);
    assert_eq!(
        bytes.charged(),
        (cost(PLAIN) + cost(GATED), cost(PLAIN) + cost(GATED))
    );
    memoized(&bytes, &reads, WRAPPED, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!(bytes.len(), 1);
    assert_eq!(bytes.charged(), (cost(WRAPPED), cost(WRAPPED)));
    // An entry over the limit by itself is answered and not remembered,
    // and what is remembered stays.
    let small = ProcessReadings::with_limits(usize::MAX, cost(PLAIN));
    memoized(&small, &reads, PLAIN, TRUSTED_MACRO_NAMES, false, None);
    assert!(cost(WRAPPED) > cost(PLAIN));
    let before = reads.get();
    for _ in 0..2 {
        let reading = memoized(&small, &reads, WRAPPED, TRUSTED_MACRO_NAMES, false, None);
        assert_eq!(
            shown(&reading),
            shown(&fresh(WRAPPED, TRUSTED_MACRO_NAMES, false, None))
        );
    }
    assert_eq!(reads.get() - before, 2);
    assert_eq!(small.len(), 1);
    memoized(&small, &reads, PLAIN, TRUSTED_MACRO_NAMES, false, None);
    assert_eq!(reads.get() - before, 2);
}

/// The bucket only finds candidates: an entry answers for its own text and
/// arguments and for nothing else, whatever bucket a lookup arrives from.
#[test]
fn an_entry_answers_only_for_its_own_text_and_arguments() {
    let features = Some(BTreeSet::from(["extra".to_string()]));
    let entry = Entry {
        source: PLAIN.into(),
        trusted: vec!["assert".to_string(), "assert_eq".to_string()],
        matches_context: true,
        default_features: features.clone(),
        settled_crates: vec!["tokio"],
        reading: Arc::default(),
        charged: 0,
    };
    let own: &[&str] = &["assert", "assert_eq"];
    let settled: &[&str] = &["tokio"];
    assert!(entry.answers(PLAIN, own, true, features.as_ref(), settled));
    let edited = PLAIN.replace("3", "4");
    assert_eq!(edited.len(), PLAIN.len());
    assert!(!entry.answers(&edited, own, true, features.as_ref(), settled));
    assert!(!entry.answers(
        &PLAIN[..PLAIN.len() - 1],
        own,
        true,
        features.as_ref(),
        settled
    ));
    assert!(!entry.answers(PLAIN, own, false, features.as_ref(), settled));
    assert!(!entry.answers(PLAIN, own, true, None, settled));
    assert!(!entry.answers(PLAIN, own, true, Some(&BTreeSet::new()), settled));
    assert!(!entry.answers(PLAIN, &["assert"], true, features.as_ref(), settled));
    assert!(!entry.answers(
        PLAIN,
        &["assert_eq", "assert"],
        true,
        features.as_ref(),
        settled
    ));
    assert!(!entry.answers(
        PLAIN,
        &["assert", "assert_eq", "x"],
        true,
        features.as_ref(),
        settled
    ));
    assert!(!entry.answers(PLAIN, own, true, features.as_ref(), &[]));
    assert!(!entry.answers(PLAIN, own, true, features.as_ref(), &["rstest"]));
}

/// The public reading's route: with a memo the second reading of one text
/// is served from it and equals a fresh one; without a memo every call
/// reads.
#[test]
fn the_public_route_reads_through_the_memo_it_is_given() {
    let memo = ProcessReadings::default();
    let reads = Cell::new(0);
    let read = || {
        reads.set(reads.get() + 1);
        fresh(GATED, TRUSTED_MACRO_NAMES, false, None)
    };
    for _ in 0..2 {
        let reading = reading_through(
            Some(&memo),
            GATED,
            TRUSTED_MACRO_NAMES,
            false,
            None,
            &[],
            read,
        );
        assert_eq!(
            shown(&reading),
            shown(&fresh(GATED, TRUSTED_MACRO_NAMES, false, None))
        );
    }
    assert_eq!((reads.get(), memo.len()), (1, 1));
    for _ in 0..2 {
        reading_through(None, GATED, TRUSTED_MACRO_NAMES, false, None, &[], read);
    }
    assert_eq!((reads.get(), memo.len()), (3, 1));
}

#[test]
fn threads_that_miss_together_get_one_kept_reading() {
    let memo = ProcessReadings::default();
    let barrier = std::sync::Barrier::new(4);
    let readings: Vec<Arc<OwnerPinAssertions>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let (memo, barrier) = (&memo, &barrier);
                scope.spawn(move || {
                    memo.reading(GATED, TRUSTED_MACRO_NAMES, false, None, &[], || {
                        barrier.wait();
                        fresh(GATED, TRUSTED_MACRO_NAMES, false, None)
                    })
                })
            })
            .collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().ok())
            .collect()
    });
    assert_eq!(readings.len(), 4);
    assert_eq!(memo.len(), 1);
    let kept = memo.reading(
        GATED,
        TRUSTED_MACRO_NAMES,
        false,
        None,
        &[],
        OwnerPinAssertions::default,
    );
    assert!(readings.iter().all(|reading| Arc::ptr_eq(reading, &kept)));
}

/// One-shot commands never enable the memo, so the public reading computes
/// every time there.
#[test]
fn the_memo_is_off_until_a_process_enables_it() {
    assert!(process_readings().is_none());
}
