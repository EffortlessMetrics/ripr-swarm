//! Classifies the changed files of one Python diff on several workers.
//!
//! A changed line's verdict reads the run's shared facts (owners, tests,
//! sources) and its own file's diff, so files do not depend on each other. On
//! a large repository each line scans thousands of tests, and one thread did
//! that for every file while the other cores idled (#20592).

use super::PythonTest;
use super::related_tests::{PARALLEL_RELATION_MIN_TESTS, RelatedCandidateMemo, SharedTestIndexes};
use crate::analysis::diff::ChangedFile;
use crate::analysis::{cancellation, committed_source};
use rayon::prelude::*;

/// Classification recurses over source nesting, so its workers get the stack
/// the Rust classifier's workers get, not the pool's 2 MiB default.
const WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

/// `classify` for each of `files`, in the order of `files`.
///
/// One file, or a workspace whose tests are too few to repay the hand-off,
/// stays on the calling thread. Each file gets its own memo: the owner facts a
/// memo keeps belong to one file, and what indexes every test is built once
/// before the workers start and shared.
pub(super) fn classify_each<'a, T: Send>(
    files: &[&ChangedFile],
    all_tests: &'a [PythonTest],
    classify: impl Fn(&ChangedFile, &mut RelatedCandidateMemo<'a>) -> T + Sync,
) -> Vec<T> {
    if files.len() > 1
        && all_tests.len() >= PARALLEL_RELATION_MIN_TESTS
        && let Ok(pool) = rayon::ThreadPoolBuilder::new()
            .stack_size(WORKER_STACK_BYTES)
            .thread_name(|worker| format!("ripr-python-classify-{worker}"))
            .build()
    {
        let token = cancellation::current_token();
        let overlay = committed_source::current_overlay();
        return pool.install(|| {
            let indexes = SharedTestIndexes::new(all_tests);
            files
                .par_iter()
                // Files differ in cost by orders of magnitude, so none waits
                // behind another in one worker's share.
                .with_max_len(1)
                .map(|changed| {
                    cancellation::with_optional_token(token.as_ref(), || {
                        committed_source::with_overlay(overlay.clone(), || {
                            classify(changed, &mut indexes.memo())
                        })
                    })
                })
                .collect()
        });
    }
    let mut memo = RelatedCandidateMemo::default();
    files
        .iter()
        .map(|changed| classify(changed, &mut memo))
        .collect()
}

#[cfg(test)]
mod tests;
