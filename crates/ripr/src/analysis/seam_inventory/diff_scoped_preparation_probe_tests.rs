use std::cell::Cell;

thread_local! {
    static PREPARATIONS: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record() {
    PREPARATIONS.with(|count| count.set(count.get() + 1));
}

pub(crate) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
    PREPARATIONS.with(|count| count.set(0));
    let result = work();
    (result, PREPARATIONS.with(Cell::get))
}
