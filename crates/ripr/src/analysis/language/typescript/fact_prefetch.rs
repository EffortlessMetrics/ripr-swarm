//! Parallel lookahead for the per-file TypeScript fact loop (#13832).
//!
//! The workspace fact loop in `analyze_diff_with_read_limits_and_handwritten`
//! derives every file's facts serially: one guarded parse per file, plus the
//! test extraction for test files. On a cold run over a large monorepo
//! (vscode: about 15k files) that serial derivation is most of the wall time.
//!
//! Both derivations are pure functions of their inputs and already run on a
//! large-stack parse worker ([`super::parse::parse_on_worker`]); the worker is
//! reused across parses, so its thread-local caches persist, but every one of
//! them is keyed by its full inputs and no caller thread state reaches them.
//! This module derives a window of upcoming files on a few threads at once; the loop then seeds each result into the
//! process-lifetime cache immediately before its own unchanged lookup, which
//! serves the seeded value. The loop body, its order, its cache admissions
//! and every output stay exactly as in the serial run.
//!
//! A file is only prefetched when it is not already in memory. When a
//! persisted envelope can serve it, the worker reads and validates that
//! envelope instead of parsing, and the loop takes the loaded value where it
//! would have read the file itself: after a small edit nearly every file is
//! such a hit, and reading them one at a time was the longest serial step of
//! a repeated check. A read that is not a clean hit is dropped, so the loop's
//! own lookup counts the miss or discloses the corrupt entry. A derivation
//! that fails (worker refusal or panic) is dropped too, so the loop
//! recomputes it serially and discloses exactly as before.
//!
//! [`map_in_parallel`] is the same bounded pool for a later pass that parses
//! many files ([`super::loaded_module_prototype_writes`], the search for a
//! replaced `Math`).

use super::extraction_cache::{self, FileFacts, TestExtraction};
use super::fact_store::{PersistedFileFacts, TypeScriptFileFactKey, TypeScriptFileFactStore};
use super::tsconfig::TsAliasMap;
use crate::analysis::committed_source::with_overlay;
use crate::analysis::seam_cache::CacheLoad;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Upper bound on lookahead threads. Each runs one parse worker at a time.
const MAX_WORKERS: usize = 8;
/// Files derived per window and worker. Small enough that a window's results
/// are short-lived, large enough to amortize the thread start per window.
const FILES_PER_WORKER: usize = 16;
/// Items a [`map_in_parallel`] thread must have to be worth starting.
const MIN_ITEMS_PER_WORKER: usize = 4;

/// One file the loop will read or derive.
pub(super) struct PrefetchRequest<'a> {
    pub(super) relative: &'a Path,
    pub(super) source: &'a str,
    /// Also derive the test extraction (a test file whose extraction is not
    /// already in memory).
    pub(super) tests: bool,
    /// The store that may hold this file's facts; `None` when the loop would
    /// not consult it either.
    pub(super) store: Option<&'a TypeScriptFileFactStore>,
}

/// Results of one window, consumed by the loop as it reaches each file.
#[derive(Default)]
pub(super) struct Prefetched {
    facts: HashMap<PathBuf, FileFacts>,
    tests: HashMap<PathBuf, TestExtraction>,
    stored: HashMap<PathBuf, (TypeScriptFileFactKey, PersistedFileFacts)>,
}

impl Prefetched {
    /// The facts a worker loaded for `relative` from its persisted envelope,
    /// with the key they were admitted under.
    pub(super) fn take_stored(
        &mut self,
        relative: &Path,
    ) -> Option<(TypeScriptFileFactKey, PersistedFileFacts)> {
        let stored = self.stored.remove(relative)?;
        #[cfg(test)]
        LOADED_FOR_TEST.with(|loaded| loaded.set(loaded.get() + 1));
        Some(stored)
    }

    /// Seed `relative`'s prefetched facts into the process-lifetime cache so
    /// the loop's next `file_facts_cached` lookup serves them.
    pub(super) fn seed_facts(
        &mut self,
        relative: &Path,
        source: &str,
        workspace_root: &Path,
        alias_map: Option<&TsAliasMap>,
    ) {
        if let Some(facts) = self.facts.remove(relative) {
            #[cfg(test)]
            SEEDED_FOR_TEST.with(|seeded| seeded.set(seeded.get() + 1));
            extraction_cache::seed_file_facts(
                relative,
                source,
                workspace_root,
                alias_map,
                std::rc::Rc::new(facts),
            );
        }
    }

    /// Drop `relative`'s prefetched results unseeded: the loop's own lookup
    /// already served it (a persisted envelope written after the window
    /// started), and that served value stays authoritative.
    pub(super) fn discard(&mut self, relative: &Path) {
        self.facts.remove(relative);
        self.tests.remove(relative);
    }

    /// Seed `relative`'s prefetched test extraction so the loop's next
    /// `test_extraction_cached_disclosing` lookup serves it.
    pub(super) fn seed_tests(&mut self, relative: &Path, source: &str) {
        if let Some(extraction) = self.tests.remove(relative) {
            extraction_cache::seed_test_extraction(relative, source, std::rc::Rc::new(extraction));
        }
    }
}

/// Lookahead threads for this process: none on a single-CPU host, where the
/// serial loop is already the best schedule.
#[cfg(not(test))]
pub(super) fn workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_WORKERS)
}

/// Unit tests run the loop serially unless a test opts in with
/// [`with_workers`]: the suite already runs many analyses at once, each
/// prefetch thread holds a 256 MiB parse-worker stack, and the parse-worker
/// fault injection (#11132) is keyed by the initiating thread, so it must see
/// the loop's own derivation.
#[cfg(test)]
pub(super) fn workers() -> usize {
    TEST_WORKERS.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    static TEST_WORKERS: std::cell::Cell<usize> = const { std::cell::Cell::new(1) };
    /// Prefetched entries the loop actually seeded on this thread.
    pub(super) static SEEDED_FOR_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Persisted envelopes the loop took from the lookahead on this thread.
    pub(super) static LOADED_FOR_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Items [`map_in_parallel`] finished off this thread.
    pub(super) static MAPPED_FOR_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Run `run` with `workers` lookahead threads on this thread (tests only).
#[cfg(test)]
pub(super) fn with_workers<T>(workers: usize, run: impl FnOnce() -> T) -> T {
    let previous = TEST_WORKERS.with(|cell| cell.replace(workers.min(MAX_WORKERS)));
    let result = run();
    TEST_WORKERS.with(|cell| cell.set(previous));
    result
}

/// Files per window for `workers` lookahead threads.
pub(super) fn window(workers: usize) -> usize {
    workers.saturating_mul(FILES_PER_WORKER).max(1)
}

/// Load or derive `requests` on up to `workers` threads. If fewer than two
/// can be used, nothing is prefetched and the loop serves every file itself.
pub(super) fn derive_window(
    requests: &[PrefetchRequest<'_>],
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
    workers: usize,
) -> Prefetched {
    let results: Mutex<Prefetched> = Mutex::new(Prefetched::default());
    run_claimed(requests.len(), workers.min(requests.len()), |index| {
        if let Some(request) = requests.get(index) {
            derive(request, workspace_root, alias_map, &results);
        }
    });
    results.into_inner().unwrap_or_default()
}

/// `compute` of every item, in order, on up to `workers` threads. An item no
/// thread finished (a single worker, too few items, a panic) is computed by
/// the caller, so the result never depends on the schedule.
pub(super) fn map_in_parallel<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    compute: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let finished: Mutex<HashMap<usize, R>> = Mutex::new(HashMap::new());
    let workers = workers.min(items.len() / MIN_ITEMS_PER_WORKER);
    run_claimed(items.len(), workers, |index| {
        if let Some(item) = items.get(index) {
            let computed = compute(item);
            if let Ok(mut finished) = finished.lock() {
                finished.insert(index, computed);
            }
        }
    });
    let mut finished = finished.into_inner().unwrap_or_default();
    #[cfg(test)]
    MAPPED_FOR_TEST.with(|mapped| mapped.set(mapped.get() + finished.len()));
    items
        .iter()
        .enumerate()
        .map(|(index, item)| finished.remove(&index).unwrap_or_else(|| compute(item)))
        .collect()
}

/// Whether `test` holds for any item, asked on up to `workers` threads. A hit
/// stops the rest, as in `Iterator::any`.
pub(super) fn any_in_parallel<T: Sync>(
    items: &[T],
    workers: usize,
    test: impl Fn(&T) -> bool + Sync,
) -> bool {
    let found = AtomicBool::new(false);
    map_in_parallel(items, workers, |item| {
        if !found.load(Ordering::Relaxed) && test(item) {
            found.store(true, Ordering::Relaxed);
        }
    });
    found.into_inner()
}

/// Run `work` for every index below `count` on `workers` threads; none when
/// `workers` is below two. A thread that cannot be spawned leaves its share to
/// the others.
fn run_claimed(count: usize, workers: usize, work: impl Fn(usize) + Sync) {
    if workers < 2 {
        return;
    }
    // The workers read the same committed text as the calling thread.
    let overlay = crate::analysis::committed_source::current_overlay();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut spawned = Vec::with_capacity(workers);
        for _ in 0..workers {
            // A refused spawn only narrows the pool: claimed work is never
            // lost, because claims happen inside the running threads.
            let worker = std::thread::Builder::new()
                .name("ripr-ts-prefetch".to_string())
                .spawn_scoped(scope, || {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            break;
                        }
                        // A panic drops only this item's result; the caller
                        // then computes it serially, exactly as before.
                        let _done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            with_overlay(overlay.clone(), || work(index));
                        }));
                    }
                });
            spawned.extend(worker);
        }
        // The scope waits for the workers anyway. Joining also keeps their
        // handles from being dropped, which would detach threads that may be
        // exiting: glibc can crash there (#17818).
        for worker in spawned {
            let _ = worker.join();
        }
    });
}

fn derive(
    request: &PrefetchRequest<'_>,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
    results: &Mutex<Prefetched>,
) {
    if let Some(store) = request.store {
        let key =
            TypeScriptFileFactKey::new(request.relative, request.source, workspace_root, alias_map);
        match store.load(&key) {
            CacheLoad::Hit(persisted) => {
                if let Ok(mut results) = results.lock() {
                    let relative = request.relative.to_path_buf();
                    results.stored.insert(relative, (key, persisted));
                }
                return;
            }
            CacheLoad::Miss => {}
            CacheLoad::CorruptIgnored { .. } => return,
        }
    }
    let Ok(facts) = extraction_cache::compute_file_facts(
        request.relative,
        request.source,
        workspace_root,
        alias_map,
    ) else {
        return;
    };
    // The loop extracts tests only from a cleanly parsed test file.
    let tests = (request.tests && facts.parse_error.is_none())
        .then(|| {
            super::tests_extract::try_extract_tests_with_expansion(request.relative, request.source)
                .ok()
        })
        .flatten();
    if let Ok(mut results) = results.lock() {
        let relative = request.relative.to_path_buf();
        if let Some(tests) = tests {
            results.tests.insert(relative.clone(), tests);
        }
        results.facts.insert(relative, facts);
    }
}
