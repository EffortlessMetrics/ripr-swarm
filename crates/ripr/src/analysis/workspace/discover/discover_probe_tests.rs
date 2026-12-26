use std::cell::Cell;

thread_local! {
    static WALKS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record() {
    WALKS.with(|walks| walks.set(walks.get() + 1));
}

/// Run `work` with a zeroed counter and return its result plus the
/// number of discovery walks it started.
pub(crate) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
    WALKS.with(|walks| walks.set(0));
    let result = work();
    (result, WALKS.with(Cell::get))
}
