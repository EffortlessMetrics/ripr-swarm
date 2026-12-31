//! Per-run memo of [`owner_reentry`](super::owner_reentry) answers (#20592).
//!
//! Whether a function runs again inside one call depends on the function and
//! its file, not on the changed line, and answering it reads every function
//! of the file. A function with many changed lines asked it once per line.

use super::PythonOwner;
use super::owner_reentry::{marked_as_run_again, runs_again_in_its_file};
use super::related_tests::{OwnerKey, owner_key};
use std::collections::HashMap;

/// The answers for the functions of one file text. Changes are read file by
/// file, so another text replaces them.
#[derive(Default)]
pub(super) struct RunAgainMemo {
    source: String,
    answers: HashMap<OwnerKey, bool>,
}

impl RunAgainMemo {
    /// [`marked_if_run_again`](super::owner_reentry::marked_if_run_again),
    /// asked once per function while `source` stays the same. The key names
    /// the file, so two files of the same text keep their own answers.
    pub(super) fn marked_if_run_again(
        &mut self,
        owner: &PythonOwner,
        owners: &[PythonOwner],
        source: Option<&str>,
    ) -> Option<PythonOwner> {
        let source = source?;
        if owner.term_facts.runs_beyond_test_calls() {
            return None;
        }
        if self.source != source {
            self.answers.clear();
            self.source = source.to_string();
        }
        self.answers
            .entry(owner_key(owner))
            .or_insert_with(|| {
                #[cfg(test)]
                READS.with(|reads| reads.set(reads.get() + 1));
                runs_again_in_its_file(owner, owners, Some(source))
            })
            .then(|| marked_as_run_again(owner))
    }
}

#[cfg(test)]
thread_local! {
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Answers worked out on this thread, not taken from a memo.
#[cfg(test)]
pub(super) fn reads() -> usize {
    READS.with(std::cell::Cell::get)
}
