//! Unit progress during diff-scoped Rust workspace preparation (#21570).
//!
//! The listener mirrors [`super::inventory_progress`]: rayon workers capture an
//! `Arc` before they start, because they do not inherit the installing thread's
//! thread-local.

use std::cell::RefCell;
use std::sync::Arc;

type UnitsListener = Arc<dyn Fn(u64, u64) + Send + Sync>;

type SendableBoundary = Arc<dyn Fn() + Send + Sync>;

thread_local! {
    static LISTENER: RefCell<Option<UnitsListener>> = const { RefCell::new(None) };
    static INDEX_READY_BOUNDARY: RefCell<Option<SendableBoundary>> = const { RefCell::new(None) };
}

/// When discovery finds at least this many Rust files, stderr may report index
/// progress even when the ordinary progress stream is off (#21570).
pub(crate) const LARGE_WORKSPACE_FILE_THRESHOLD: usize = 500;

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

pub(crate) fn set_sendable_workspace_index_ready_boundary(boundary: Option<SendableBoundary>) {
    INDEX_READY_BOUNDARY.with(|slot| {
        *slot.borrow_mut() = boundary;
    });
}

/// Called when the Rust workspace index is ready and probe analysis begins.
pub(crate) fn signal_workspace_index_ready() {
    if let Some(boundary) = INDEX_READY_BOUNDARY.with(|slot| slot.borrow().clone()) {
        boundary();
    }
}

/// Report `completed` of `total` indexed Rust files to the listener on this thread.
pub(crate) fn report_indexed_files(completed: u64, total: u64) {
    if let Some(listener) = current_listener() {
        listener(completed, total);
        return;
    }
    if total < u64::try_from(LARGE_WORKSPACE_FILE_THRESHOLD).unwrap_or(u64::MAX) {
        return;
    }
    if crate::cli::progress::progress_suppressed_by_env() {
        return;
    }
    let report = completed == 1
        || completed == total
        || completed.is_multiple_of(250);
    if report {
        eprintln!("ripr: preparing workspace index ({completed}/{total} Rust files)");
    }
}

/// One disclosure line before a large cold index begins. Machine stdout is
/// unaffected; small workspaces stay quiet.
pub(crate) fn disclose_large_workspace_index(file_count: usize) {
    if file_count < LARGE_WORKSPACE_FILE_THRESHOLD || crate::cli::progress::progress_suppressed_by_env()
    {
        return;
    }
    eprintln!("ripr: preparing workspace index for {file_count} Rust files");
}

#[cfg(test)]
mod tests;