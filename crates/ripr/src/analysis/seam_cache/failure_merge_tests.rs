#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
//! Replay fixtures use the verbose JSON receipt. Capture dates belong to the
//! fixture, since the production stats are merged in encounter order.
use super::{FileFactCacheStats, FileFactStoreFailure, MAX_STORE_FAILURE_ROWS};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
struct Snapshot<'a> {
    captured_at: &'a str,
    #[serde(borrow)]
    receipt: Receipt<'a>,
}

#[derive(Deserialize)]
struct Receipt<'a> {
    hits: usize,
    misses: usize,
    corrupt_ignored: usize,
    stores: usize,
    store_errors: usize,
    store_failures_dropped: usize,
    #[serde(borrow)]
    store_failures: Vec<Row<'a>>,
}

#[derive(Deserialize)]
struct Row<'a> {
    path: PathBuf,
    stage: &'a str,
    error: String,
}

impl Receipt<'static> {
    fn into_stats(self) -> FileFactCacheStats {
        FileFactCacheStats {
            hits: self.hits,
            misses: self.misses,
            corrupt_ignored: self.corrupt_ignored,
            stores: self.stores,
            store_errors: self.store_errors,
            store_failures_dropped: self.store_failures_dropped,
            store_failures: self
                .store_failures
                .into_iter()
                .map(|row| FileFactStoreFailure {
                    path: row.path,
                    stage: row.stage,
                    error: row.error,
                })
                .collect(),
            ..FileFactCacheStats::zero_work()
        }
    }
}

#[test]
fn capped_snapshots_keep_the_first_rows_across_equivalent_replays() -> Result<(), serde_json::Error>
{
    let snapshots: [Snapshot; 3] = serde_json::from_str(include_str!(
        "../../../../../fixtures/file-fact-cache-failure-snapshots.json"
    ))?;
    let [middle, newest, oldest] = &snapshots;
    assert!(oldest.captured_at < middle.captured_at && middle.captured_at < newest.captured_at);
    let [middle, newest, oldest] = snapshots.map(|s| s.receipt.into_stats());
    for stats in [&middle, &newest, &oldest] {
        assert_eq!(stats.store_failures.len(), MAX_STORE_FAILURE_ROWS);
        assert!(stats.store_failures_dropped > 0);
    }

    let mut direct = FileFactCacheStats::zero_work();
    direct.merge_from(&middle);
    assert!(direct.did_work());
    // A store error alone must be observable even without diagnostic detail.
    assert!(
        FileFactCacheStats {
            store_errors: 1,
            ..FileFactCacheStats::zero_work()
        }
        .did_work()
    );
    direct.merge_from(&newest);
    direct.merge_from(&oldest);
    assert_eq!(direct.store_failures, middle.store_failures);
    assert_eq!(
        (
            direct.hits,
            direct.misses,
            direct.corrupt_ignored,
            direct.stores
        ),
        (11, 23, 35, 47)
    );
    assert_eq!(direct.store_errors, 105);
    assert_eq!(direct.store_failures_dropped, 73);
    assert_eq!(
        direct.store_failures.len() + direct.store_failures_dropped,
        direct.store_errors
    );

    // Parenthesizing the same sequence cannot change the complete result.
    let mut tail = newest.clone();
    tail.merge_from(&oldest);
    let mut regrouped = middle.clone();
    regrouped.merge_from(&tail);
    assert_eq!(regrouped, direct);

    // Once the prefix fills the cap, the remaining snapshots can trade places.
    let mut swapped_tail = middle.clone();
    swapped_tail.merge_from(&oldest);
    swapped_tail.merge_from(&newest);
    assert_eq!(swapped_tail, direct);

    // Replay a different prefix: now even the older capture wins every slot.
    let mut reordered = oldest.clone();
    reordered.merge_from(&middle);
    reordered.merge_from(&newest);
    assert_eq!(reordered.store_failures, oldest.store_failures);
    assert_ne!(reordered.store_failures, direct.store_failures);
    Ok(())
}

#[test]
fn merging_at_or_below_cap_keeps_every_row_and_carried_drops() {
    let row = |n| FileFactStoreFailure {
        path: PathBuf::from(format!("src/{n}.rs")),
        stage: "write",
        error: String::from("disk full"),
    };
    let mut merged = FileFactCacheStats::zero_work();
    assert!(!merged.did_work());
    for n in 0..MAX_STORE_FAILURE_ROWS {
        merged.merge_from(&FileFactCacheStats {
            store_errors: 1,
            store_failures: vec![row(n)],
            ..FileFactCacheStats::zero_work()
        });
        assert_eq!(merged.store_failures.len(), n + 1);
        assert_eq!(merged.store_failures_dropped, 0);
    }
    assert_eq!(
        merged.store_failures,
        (0..MAX_STORE_FAILURE_ROWS).map(row).collect::<Vec<_>>()
    );

    // Previously dropped diagnostics are still counted when all source rows fit.
    let mut fresh = FileFactCacheStats::zero_work();
    merged.store_errors += 2;
    merged.store_failures_dropped = 2;
    fresh.merge_from(&merged);
    assert_eq!(fresh, merged);
}

/// Verbose output stays silent for a run that did no cache work, so each kind
/// of work must count alone.
#[test]
fn every_kind_of_cache_work_is_work() {
    let idle = FileFactCacheStats::zero_work;
    let kinds = [
        ("hit", FileFactCacheStats { hits: 1, ..idle() }),
        (
            "miss",
            FileFactCacheStats {
                misses: 1,
                ..idle()
            },
        ),
        (
            "corrupt entry",
            FileFactCacheStats {
                corrupt_ignored: 1,
                ..idle()
            },
        ),
        (
            "store",
            FileFactCacheStats {
                stores: 1,
                ..idle()
            },
        ),
    ];
    for (kind, stats) in kinds {
        assert!(stats.did_work(), "{kind}");
    }
}

#[test]
fn the_store_failure_message_names_rows_and_drops_only_when_there_are_any() {
    let row = FileFactStoreFailure {
        path: PathBuf::from("src/a.rs"),
        stage: "write",
        error: String::from("disk full"),
    };
    let message = |failures: Vec<FileFactStoreFailure>, dropped: usize| {
        FileFactCacheStats {
            store_errors: 3,
            store_failures: failures,
            store_failures_dropped: dropped,
            ..FileFactCacheStats::zero_work()
        }
        .store_failure_diagnostic()
    };
    assert_eq!(
        message(Vec::new(), 0).as_deref(),
        Some("file fact cache store failed 3 time(s)")
    );
    assert_eq!(
        message(vec![row.clone()], 0).as_deref(),
        Some("file fact cache store failed 3 time(s): src/a.rs at write stage: disk full")
    );
    assert_eq!(
        message(vec![row], 2).as_deref(),
        Some(
            "file fact cache store failed 3 time(s): src/a.rs at write stage: disk full \
             (2 additional failure(s) not shown)"
        )
    );
}
