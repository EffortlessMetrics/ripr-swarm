//! Unit progress during diff-scoped Rust workspace preparation (#21570).
//!
//! The listener mirrors [`super::inventory_progress`]: rayon workers capture an
//! `Arc` before they start, because they do not inherit the installing thread's
//! thread-local.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use crate::analysis::rust_index::SecondaryPassGuard;

type UnitsListener = Arc<dyn Fn(u64, u64) + Send + Sync>;

thread_local! {
    static LISTENER: RefCell<Option<UnitsListener>> = const { RefCell::new(None) };
}

/// When discovery finds at least this many Rust files, stderr may report index
/// progress even when the ordinary progress stream is off (#21570).
pub(crate) const LARGE_WORKSPACE_FILE_THRESHOLD: usize = 500;

/// Emits the `preparing_workspace` → `analyzing` progress boundary (#21570).
pub(crate) trait WorkspaceIndexReadyHook {
    fn emit_rust_workspace_index_ready_boundary(&mut self);
}

/// Run `work` with optional unit hooks installed on this thread.
pub(crate) fn with_listener<R>(listener: Option<UnitsListener>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<UnitsListener>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LISTENER.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let restore = Restore(LISTENER.with(|slot| slot.replace(listener)));
    let _restore = restore;
    work()
}

pub(crate) fn current_listener() -> Option<UnitsListener> {
    LISTENER.with(|slot| slot.borrow().clone())
}

fn voluntary_index_disclosure_allowed() -> bool {
    !crate::env_progress::voluntary_progress_suppressed() && !SecondaryPassGuard::active()
}

/// Report `completed` of `total` indexed Rust files to the listener on this thread.
pub(crate) fn report_indexed_files(completed: u64, total: u64) {
    if let Some(listener) = current_listener() {
        let _ = catch_unwind(AssertUnwindSafe(|| listener(completed, total)));
        return;
    }
    if total < u64::try_from(LARGE_WORKSPACE_FILE_THRESHOLD).unwrap_or(u64::MAX) {
        return;
    }
    if !voluntary_index_disclosure_allowed() {
        return;
    }
    let report = completed == 1 || completed == total || completed.is_multiple_of(250);
    if report {
        eprintln_best_effort!("ripr: preparing workspace index ({completed}/{total} Rust files)");
    }
}

/// One disclosure line before a large cold index begins. Machine stdout is
/// unaffected; small workspaces stay quiet.
pub(crate) fn disclose_large_workspace_index(file_count: usize) {
    if file_count < LARGE_WORKSPACE_FILE_THRESHOLD || !voluntary_index_disclosure_allowed() {
        return;
    }
    eprintln_best_effort!("ripr: preparing workspace index for {file_count} Rust files");
}

#[cfg(test)]
mod tests;
