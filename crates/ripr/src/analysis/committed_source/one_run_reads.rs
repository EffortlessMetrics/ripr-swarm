//! One answer per run for the two Git reads that several parts of one check
//! make with the same arguments (#16632).
//!
//! The ignored-file status and the prefix of the root are read by the diff
//! loader, the workspace walk and the local-source notes. Each read starts a
//! Git process, and the status one starts a second for the filter listing;
//! on Windows a process start costs 150 ms and more. Inside
//! [`with_one_read_per_run`] the first successful answer for a root is kept
//! and the later asks get it. A failed read is not kept, so the next ask
//! reports its own failure. Outside a scope every ask starts Git, as before:
//! the editor server must see a file that became ignored between two saves.

use super::{CoreError, git_bytes};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `git status` arguments that list untracked and ignored paths under the
/// root: an ignored directory is one `dir/` record.
const IGNORED_STATUS_ARGS: [&str; 7] = [
    "status",
    "--porcelain",
    "-z",
    "--untracked-files=all",
    "--ignored=matching",
    "--",
    ".",
];

const SHOW_PREFIX_ARGS: [&str; 2] = ["rev-parse", "--show-prefix"];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Read {
    IgnoredStatus,
    ShowPrefix,
}

type SharedReads = Arc<Mutex<HashMap<(PathBuf, Read), Vec<u8>>>>;

thread_local! {
    /// `Some` while [`with_one_read_per_run`] runs on this thread.
    static READS: std::cell::RefCell<Option<SharedReads>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Git processes [`read`] started on this thread.
    pub(super) static GIT_STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The reads open on one thread, in a form a worker thread can install.
#[derive(Clone)]
pub(crate) struct OneRunReadScope(Option<SharedReads>);

/// The scope open on this thread, or an empty one outside
/// [`with_one_read_per_run`].
pub(crate) fn current_one_run_read_scope() -> OneRunReadScope {
    OneRunReadScope(READS.with(|reads| reads.borrow().clone()))
}

/// Run `body` with `scope` installed on this thread, restoring what was here
/// before. A thread started for part of a run does not inherit thread-locals.
pub(crate) fn with_one_run_read_scope<T>(scope: &OneRunReadScope, body: impl FnOnce() -> T) -> T {
    let Some(reads) = scope.0.clone() else {
        return body();
    };
    struct Restore(Option<SharedReads>);
    impl Drop for Restore {
        fn drop(&mut self) {
            READS.with(|reads| *reads.borrow_mut() = self.0.take());
        }
    }
    let previous = READS.with(|slot| slot.borrow_mut().replace(reads));
    let _restore = Restore(previous);
    body()
}

/// Run `body` with each of the shared reads made at most once per root. The
/// answers are dropped when `body` returns. A nested call joins the open
/// scope.
pub(crate) fn with_one_read_per_run<T>(body: impl FnOnce() -> T) -> T {
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            READS.with(|reads| reads.borrow_mut().take());
        }
    }
    let opened = READS.with(|reads| {
        let mut reads = reads.borrow_mut();
        let opened = reads.is_none();
        if opened {
            *reads = Some(Arc::new(Mutex::new(HashMap::new())));
        }
        opened
    });
    // `then`, not `then_some`: a guard built for a nested call would close
    // the outer scope.
    let _close = opened.then(|| Close);
    body()
}

/// `git status` for untracked and ignored paths under `root`, raw.
pub(super) fn ignored_status(
    root: &Path,
    deadline: Option<Duration>,
) -> Result<Vec<u8>, CoreError> {
    read(root, Read::IgnoredStatus, &IGNORED_STATUS_ARGS, deadline)
}

/// `git rev-parse --show-prefix` in `root`, raw.
pub(super) fn show_prefix(root: &Path, deadline: Option<Duration>) -> Result<Vec<u8>, CoreError> {
    read(root, Read::ShowPrefix, &SHOW_PREFIX_ARGS, deadline)
}

fn read(
    root: &Path,
    which: Read,
    args: &[&str],
    deadline: Option<Duration>,
) -> Result<Vec<u8>, CoreError> {
    let ask = || {
        #[cfg(test)]
        GIT_STARTS.with(|starts| starts.set(starts.get() + 1));
        git_bytes(root, args, deadline)
    };
    let Some(reads) = READS.with(|reads| reads.borrow().clone()) else {
        return ask();
    };
    // An inherited repository selector makes Git answer for another
    // repository whatever `root` is, and callers differ in whether they
    // refuse it first, so nothing is shared then.
    if crate::git::inherited_repository_selector().is_some() {
        return ask();
    }
    let key = (
        std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf()),
        which,
    );
    // The ask is inside the lock so two threads cannot both start the same
    // Git process before the first answer is stored.
    let mut reads = reads
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(answer) = reads.get(&key) {
        return Ok(answer.clone());
    }
    let answer = ask()?;
    reads.insert(key, answer.clone());
    Ok(answer)
}

#[cfg(test)]
#[path = "one_run_reads/tests.rs"]
mod tests;
