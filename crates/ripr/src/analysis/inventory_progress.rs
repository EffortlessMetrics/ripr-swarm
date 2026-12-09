//! Honest inventory-unit reporting for repo-scope walks (#8643).
//!
//! The evidence pass already knows how many seams it will evaluate. This
//! module carries that denominator to the progress producer without inventing
//! a second stage vocabulary or a percentage. A listener is installed only
//! for the duration of a repo inventory; rayon workers capture the `Arc`
//! before they start, because they do not inherit this thread-local.
//!
//! Unknown totals stay unknown: no listener means no reports.

use std::cell::RefCell;
use std::sync::Arc;

type UnitsListener = Arc<dyn Fn(u64, u64) + Send + Sync>;

thread_local! {
    static LISTENER: RefCell<Option<UnitsListener>> = const { RefCell::new(None) };
}

/// Run `work` with `listener` installed on this thread, restoring the previous
/// listener even if `work` panics.
pub(crate) fn with_listener<R>(listener: Option<UnitsListener>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<UnitsListener>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LISTENER.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let previous = LISTENER.with(|slot| slot.replace(listener));
    let _restore = Restore(previous);
    work()
}

/// Clone the listener installed on this thread, if any.
pub(crate) fn current_listener() -> Option<UnitsListener> {
    LISTENER.with(|slot| slot.borrow().clone())
}

/// Report `completed` of `total` to the listener on this thread, if any.
/// Rayon workers should call a captured listener instead of this helper.
pub(crate) fn report_units(completed: u64, total: u64) {
    if let Some(listener) = current_listener() {
        listener(completed, total);
    }
}

#[cfg(test)]
mod tests;
