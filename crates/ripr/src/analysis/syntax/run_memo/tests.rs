#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::{Product, enter, memoize};
use std::cell::Cell;

fn counted(calls: &Cell<usize>, product: Product, line: usize, source: &str) -> usize {
    memoize(product, line, source, || {
        calls.set(calls.get() + 1);
        source.len() + line
    })
}

#[test]
fn computes_every_call_outside_a_scope() {
    let calls = Cell::new(0);
    for _ in 0..3 {
        assert_eq!(counted(&calls, Product::ExternalDocs, 0, "abc"), 3);
    }
    assert_eq!(calls.get(), 3, "no scope means no memo");
}

#[test]
fn computes_once_per_source_within_a_scope() {
    let calls = Cell::new(0);
    let _scope = enter();
    for _ in 0..3 {
        assert_eq!(counted(&calls, Product::ExternalDocs, 0, "abc"), 3);
    }
    assert_eq!(calls.get(), 1);
    assert_eq!(counted(&calls, Product::ExternalDocs, 0, "abcd"), 4);
    assert_eq!(calls.get(), 2, "different text is a different entry");
}

#[test]
fn product_and_discriminator_are_part_of_the_key() {
    let calls = Cell::new(0);
    let _scope = enter();
    counted(&calls, Product::ExternalDocs, 0, "abc");
    counted(&calls, Product::LocalTestMacros, 0, "abc");
    assert_eq!(counted(&calls, Product::FunctionOracles, 7, "abc"), 10);
    assert_eq!(counted(&calls, Product::FunctionOracles, 8, "abc"), 11);
    assert_eq!(calls.get(), 4);
}

#[test]
fn the_outermost_scope_clears_the_memo() {
    let calls = Cell::new(0);
    {
        let _outer = enter();
        {
            let _inner = enter();
            counted(&calls, Product::ExternalDocs, 0, "abc");
        }
        counted(&calls, Product::ExternalDocs, 0, "abc");
        assert_eq!(calls.get(), 1, "a nested scope shares the outer entries");
    }
    let _next = enter();
    counted(&calls, Product::ExternalDocs, 0, "abc");
    assert_eq!(calls.get(), 2, "a later scope starts empty");
}

#[test]
fn a_stored_value_of_another_type_is_recomputed() {
    let _scope = enter();
    let first: u8 = memoize(Product::ExternalDocs, 0, "abc", || 1u8);
    let second: u16 = memoize(Product::ExternalDocs, 0, "abc", || 2u16);
    assert_eq!((first, second), (1, 2));
}

#[test]
fn memoize_many_matches_serial_memoize_and_fills_the_scope() {
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let compute = |source: &str| {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        source.len()
    };
    let sources = ["a", "bb", "a", "ccc"];
    // No scope: every call computes, like `memoize`.
    let unscoped = super::memoize_many(Product::ExternalDocs, &sources, compute);
    assert_eq!(unscoped, vec![1, 2, 1, 3]);
    assert_eq!(calls.swap(0, std::sync::atomic::Ordering::Relaxed), 4);
    let _scope = enter();
    let scoped = super::memoize_many(Product::ExternalDocs, &sources, compute);
    assert_eq!(scoped, vec![1, 2, 1, 3]);
    assert_eq!(
        calls.swap(0, std::sync::atomic::Ordering::Relaxed),
        3,
        "a repeated text is computed once"
    );
    // The products now sit in this thread's scope for the serial path.
    let serial = Cell::new(0);
    assert_eq!(counted(&serial, Product::ExternalDocs, 0, "bb"), 2);
    assert_eq!(serial.get(), 0, "the batch stored its products");
    let again = super::memoize_many(Product::ExternalDocs, &sources, compute);
    assert_eq!(again, vec![1, 2, 1, 3]);
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    // A different product is a different entry.
    let other = super::memoize_many(Product::LocalTestMacros, &["a"], compute);
    assert_eq!(other, vec![1]);
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn memoize_many_computes_in_line_on_a_pool_worker_and_shares_keys() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build();
    assert!(pool.is_ok(), "test pool must build");
    let Ok(pool) = pool else {
        return;
    };
    let sources = ["a", "bb", "a", "ccc"];
    let (answers, stored_threads) = pool.install(|| {
        let _scope = enter();
        let caller = std::thread::current().id();
        let threads = std::sync::Mutex::new(Vec::new());
        let answers = super::memoize_many(Product::ExternalDocs, &sources, |source| {
            if let Ok(mut seen) = threads.lock() {
                seen.push(std::thread::current().id());
            }
            source.len()
        });
        // The worker's own scope now serves the serial and the `""`-extra forms.
        let serial = Cell::new(0);
        assert_eq!(counted(&serial, Product::ExternalDocs, 0, "bb"), 2);
        assert_eq!(serial.get(), 0, "the batch stored under the plain key");
        let extra = super::memoize_with(Product::ExternalDocs, 0, "", "ccc", || 99usize);
        assert_eq!(extra, 3);
        let seen = threads.lock().map(|seen| seen.clone()).unwrap_or_default();
        (answers, (caller, seen))
    });
    assert_eq!(answers, vec![1, 2, 1, 3]);
    let (caller, seen) = stored_threads;
    assert_eq!(seen.len(), 3, "a repeated text is computed once");
    assert!(
        seen.iter().all(|id| *id == caller),
        "a pool worker computes in line instead of fanning out"
    );
}

#[test]
fn memo_stats_count_scoped_hits_and_misses_only() {
    // Deltas, not absolutes: parallel tests share the process counters,
    // and other activity can only add to a delta. Calls outside a scope
    // return before any counter is touched (see `memoize_with`), so
    // only the scoped sequence below is asserted.
    let calls = Cell::new(0);
    let before = super::memo_stats();
    {
        let _scope = enter();
        counted(&calls, Product::SourceNamings, 41, "scoped-9575");
        counted(&calls, Product::SourceNamings, 41, "scoped-9575");
        counted(&calls, Product::SourceNamings, 41, "scoped-other-9575");
        let batch = super::memoize_many(
            Product::SourceNamings,
            &["scoped-9575", "batch-9575", "batch-9575"],
            |source| source.len(),
        );
        assert_eq!(batch.len(), 3);
    }
    let delta = super::memo_stats().since(before);
    // Serial: 1 miss + 1 hit + 1 miss. Batch: "scoped-9575" hits under
    // the plain key only if discriminator/extra match — it does not
    // (serial used discriminator 41), so the batch pays 2 misses and
    // the repeated text is 1 hit.
    assert!(delta.misses >= 4, "misses: {delta:?}");
    assert!(delta.hits >= 2, "hits: {delta:?}");
}

#[test]
fn the_query_beside_the_source_is_part_of_the_key() {
    let calls = Cell::new(0);
    let _scope = enter();
    let ask = |extra: &str| {
        super::memoize_with(Product::ForeignEntryImport, 0, extra, "src", || {
            calls.set(calls.get() + 1);
            extra.len()
        })
    };
    assert_eq!((ask("a"), ask("a"), ask("bcd")), (1, 1, 3));
    assert_eq!(calls.get(), 2, "same query reuses, another query computes");
    // An empty query is the plain form's entry.
    assert_eq!(counted(&calls, Product::ForeignEntryImport, 0, "src"), 3);
    assert_eq!(
        super::memoize_with(Product::ForeignEntryImport, 0, "", "src", || 99usize),
        3
    );
}
