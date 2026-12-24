use std::cell::Cell;

thread_local! {
    static HIGH_WATER: Cell<usize> = const { Cell::new(0) };
}

pub(in crate::analysis::facts) fn record(live: usize) {
    HIGH_WATER.with(|high| high.set(high.get().max(live)));
}

/// Reset, run `work` on this thread, and return its result with the
/// observed high-water mark.
pub(in crate::analysis::facts) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
    HIGH_WATER.with(|high| high.set(0));
    let result = work();
    (result, HIGH_WATER.with(Cell::get))
}
