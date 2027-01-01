use std::cell::Cell;

thread_local! {
    static BUILDS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record() {
    BUILDS.with(|builds| builds.set(builds.get() + 1));
}

thread_local! {
    static INCLUDE_REBASES: Cell<usize> = const { Cell::new(0) };
}

/// Reuse fell back to a fresh build because an added file may re-parent
/// function identities, moved the retained include view, or revived a
/// withheld file's tests (a retraction counts too, and so does a core
/// without its parsed copy).
pub(super) fn record_include_rebase() {
    INCLUDE_REBASES.with(|count| count.set(count.get() + 1));
}

/// Run `work` and return its result plus how many reuses fell back to a
/// fresh build for the reasons above.
pub(crate) fn observe_rebase_fallbacks<T>(work: impl FnOnce() -> T) -> (T, usize) {
    INCLUDE_REBASES.with(|count| count.set(0));
    let result = work();
    (result, INCLUDE_REBASES.with(Cell::get))
}

/// Run `work` with a zeroed counter and return its result plus the
/// number of index-build phases it started.
pub(crate) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
    BUILDS.with(|builds| builds.set(0));
    let result = work();
    (result, BUILDS.with(Cell::get))
}
