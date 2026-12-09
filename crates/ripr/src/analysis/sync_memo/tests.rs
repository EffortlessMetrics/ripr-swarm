#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::sync_memo"))]
use super::SyncMemo;
use std::collections::BTreeMap;

#[test]
fn memo_is_shared_across_threads_and_keeps_entries() {
    let memo: SyncMemo<BTreeMap<u32, u32>> = SyncMemo::default();
    std::thread::scope(|scope| {
        for key in 0..4u32 {
            let memo = &memo;
            scope.spawn(move || {
                memo.borrow_mut().insert(key, key * 10);
            });
        }
    });
    let seen: Vec<(u32, u32)> = memo.borrow().iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(seen, vec![(0, 0), (1, 10), (2, 20), (3, 30)]);
}

#[test]
fn a_nested_borrow_on_one_thread_panics_instead_of_deadlocking() {
    let memo: SyncMemo<u32> = SyncMemo::default();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _outer = memo.borrow();
        let _inner = memo.borrow();
    }));
    assert!(outcome.is_err(), "re-entry must fail loudly in tests");
}

#[test]
fn the_holder_is_released_so_a_later_borrow_succeeds() {
    let memo: SyncMemo<u32> = SyncMemo::new(7);
    {
        let mut guard = memo.borrow_mut();
        *guard += 1;
    }
    assert_eq!(*memo.borrow(), 8);
}

#[test]
fn get_or_build_runs_the_builder_outside_the_lock() {
    use std::sync::Arc;
    let memo: SyncMemo<BTreeMap<u8, Arc<u32>>> = SyncMemo::default();
    let first = memo.get_or_build(&1, || {
        // A builder that reads the same memo would panic (and in a
        // release build deadlock) if the lock were still held.
        assert!(memo.borrow().is_empty());
        10
    });
    let rebuilt = std::cell::Cell::new(false);
    let second = memo.get_or_build(&1, || {
        rebuilt.set(true);
        99
    });
    assert!(!rebuilt.get(), "a hit must not run the builder");
    assert_eq!((*first, *second), (10, 10));
    assert!(
        Arc::ptr_eq(&first, &second),
        "a hit returns the stored entry"
    );
}

#[test]
fn get_or_build_keeps_the_first_entry_when_workers_miss_together() {
    use std::sync::Arc;
    let memo: SyncMemo<BTreeMap<u8, Arc<usize>>> = SyncMemo::default();
    let barrier = std::sync::Barrier::new(4);
    let seen: Vec<usize> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4usize)
            .map(|id| {
                let (memo, barrier) = (&memo, &barrier);
                scope.spawn(move || {
                    *memo.get_or_build(&0, || {
                        // Every worker is inside its builder before any
                        // inserts, so all four miss.
                        barrier.wait();
                        id
                    })
                })
            })
            .collect();
        workers.into_iter().filter_map(|w| w.join().ok()).collect()
    });
    assert_eq!(seen.len(), 4);
    assert!(
        seen.iter().all(|value| *value == seen[0]),
        "every worker must see the one stored entry, got {seen:?}"
    );
}

#[test]
fn clone_copies_the_current_entries() {
    let memo: SyncMemo<Vec<u8>> = SyncMemo::new(vec![1, 2]);
    let copy = memo.clone();
    memo.borrow_mut().push(3);
    assert_eq!(*copy.borrow(), vec![1, 2]);
    assert_eq!(*memo.borrow(), vec![1, 2, 3]);
}
