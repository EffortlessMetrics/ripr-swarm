//! Test-only injection of a ctime movement into the stat witness, scoped to
//! the calling thread and restored on drop (#18023).

use std::cell::Cell;

std::thread_local! {
    static SKEW_SECS: Cell<i64> = const { Cell::new(0) };
}

pub(super) fn current() -> i64 {
    SKEW_SECS.with(Cell::get)
}

/// Restores the previous skew when dropped.
pub(crate) struct Guard(i64);

/// Shifts every ctime the witness observes on this thread by `secs`.
pub(crate) fn apply(secs: i64) -> Guard {
    Guard(SKEW_SECS.with(|cell| cell.replace(secs)))
}

impl Drop for Guard {
    fn drop(&mut self) {
        SKEW_SECS.with(|cell| cell.set(self.0));
    }
}
