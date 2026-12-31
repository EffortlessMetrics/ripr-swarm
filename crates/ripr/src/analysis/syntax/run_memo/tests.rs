#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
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

/// #13754: a long-lived server keeps the products that are pure in their
/// key between scopes. An unchanged text is answered from the earlier
/// scope, a changed text is computed, and a product that reads state
/// outside its key is dropped with its scope as before.
#[test]
fn a_keeping_thread_keeps_only_pure_products_between_scopes() {
    use super::with_pure_products_kept;
    let calls = Cell::new(0);
    with_pure_products_kept(100, || {
        for round in 0..3 {
            let _scope = enter();
            assert_eq!(counted(&calls, Product::ModuleStaticsByFn, 2, "abc"), 5);
            assert_eq!(counted(&calls, Product::FunctionOracles, 2, "abc"), 5);
            assert_eq!(
                calls.get(),
                2,
                "round {round}: computed once, kept afterwards"
            );
        }
        {
            let _scope = enter();
            // The text, the discriminator and the product are each still
            // part of the key across scopes.
            assert_eq!(counted(&calls, Product::ModuleStaticsByFn, 2, "abd"), 5);
            assert_eq!(counted(&calls, Product::ModuleStaticsByFn, 3, "abc"), 6);
            assert_eq!(counted(&calls, Product::ModuleScopes, 2, "abc"), 5);
            assert_eq!(calls.get(), 5);
        }
        for product in [Product::CargoMetadataProbe, Product::ForeignEntryImport] {
            assert!(!product.pure_in_its_key());
            let before = calls.get();
            for _ in 0..2 {
                let _scope = enter();
                counted(&calls, product, 0, "abc");
                counted(&calls, product, 0, "abc");
            }
            assert_eq!(
                calls.get(),
                before + 2,
                "{}: shared within a scope, computed again in the next",
                product.name()
            );
        }
    });
    // Nothing is kept once the thread stops keeping, and an ordinary thread
    // starts every scope empty.
    for _ in 0..2 {
        let before = calls.get();
        let _scope = enter();
        counted(&calls, Product::ModuleStaticsByFn, 2, "abc");
        assert_eq!(calls.get(), before + 1);
    }
}

#[test]
fn a_keeping_thread_drops_everything_past_its_limit() {
    use super::with_pure_products_kept;
    let calls = Cell::new(0);
    with_pure_products_kept(2, || {
        {
            let _scope = enter();
            counted(&calls, Product::ModuleScopes, 0, "a");
            counted(&calls, Product::ModuleScopes, 0, "b");
        }
        {
            let _scope = enter();
            counted(&calls, Product::ModuleScopes, 0, "a");
            counted(&calls, Product::ModuleScopes, 0, "b");
            assert_eq!(calls.get(), 2, "two entries fit the limit");
            // A third entry is served within its scope and takes the kept
            // set over the limit when the scope ends.
            counted(&calls, Product::ModuleScopes, 0, "c");
            counted(&calls, Product::ModuleScopes, 0, "c");
            assert_eq!(calls.get(), 3);
        }
        let _scope = enter();
        for source in ["a", "b", "c"] {
            assert_eq!(counted(&calls, Product::ModuleScopes, 0, source), 1);
        }
        assert_eq!(calls.get(), 6, "dropped entries are computed again");
    });
}

/// What a keeping thread holds follows what its recent scopes used: an
/// entry is dropped once [`super::KEPT_SCOPES`] scopes end without using it,
/// and an entry that keeps being served stays.
#[test]
fn a_keeping_thread_drops_entries_no_recent_scope_used() {
    use super::{KEPT_SCOPES, with_pure_products_kept};
    let calls = Cell::new(0);
    with_pure_products_kept(100, || {
        {
            let _scope = enter();
            counted(&calls, Product::ModuleScopes, 0, "stays");
            counted(&calls, Product::ModuleScopes, 0, "edited away");
        }
        // One scope fewer than the window leaves the unused entry in place.
        for _ in 0..KEPT_SCOPES - 1 {
            let _scope = enter();
            counted(&calls, Product::ModuleScopes, 0, "stays");
        }
        assert_eq!(calls.get(), 2);
        {
            let _scope = enter();
            counted(&calls, Product::ModuleScopes, 0, "edited away");
            assert_eq!(
                calls.get(),
                2,
                "still kept inside the window, and used again"
            );
        }
        for _ in 0..KEPT_SCOPES {
            let _scope = enter();
            counted(&calls, Product::ModuleScopes, 0, "stays");
        }
        let _scope = enter();
        counted(&calls, Product::ModuleScopes, 0, "stays");
        assert_eq!(calls.get(), 2, "an entry every scope uses is never dropped");
        counted(&calls, Product::ModuleScopes, 0, "edited away");
        assert_eq!(
            calls.get(),
            3,
            "unused for the whole window: computed again"
        );
    });
}

/// The batch form reads and fills the same kept entries as the single form.
#[test]
fn memoize_many_reads_and_fills_kept_entries_across_scopes() {
    use super::{memoize_many, with_pure_products_kept};
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let many = |sources: &[&str]| {
        memoize_many(Product::InvokedCallbackParams, sources, |source| {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            source.len()
        })
    };
    let asked = || calls.load(std::sync::atomic::Ordering::Relaxed);
    with_pure_products_kept(100, || {
        {
            let _scope = enter();
            assert_eq!(many(&["a", "bb"]), vec![1, 2]);
        }
        assert_eq!(asked(), 2);
        {
            let _scope = enter();
            assert_eq!(many(&["bb", "ccc", "a"]), vec![2, 3, 1]);
            assert_eq!(asked(), 3, "only the new text is computed");
        }
        let _scope = enter();
        let single = Cell::new(0);
        let one: usize = memoize(Product::InvokedCallbackParams, 0, "ccc", || {
            single.set(single.get() + 1);
            3usize
        });
        assert_eq!(
            (one, single.get()),
            (3, 0),
            "the single form reads the batch's entry"
        );
    });
    {
        let _scope = enter();
        assert_eq!(many(&["a"]), vec![1]);
    }
    assert_eq!(asked(), 4, "an ordinary thread kept nothing");
}
