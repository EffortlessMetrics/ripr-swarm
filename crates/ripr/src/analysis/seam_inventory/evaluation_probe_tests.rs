use std::cell::Cell;

thread_local! {
    static EVALUATED: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn record(count: usize) {
    EVALUATED.with(|evaluated| evaluated.set(evaluated.get() + count));
}

pub(crate) fn reset() {
    EVALUATED.with(|evaluated| evaluated.set(0));
}

pub(crate) fn evaluated() -> usize {
    EVALUATED.with(Cell::get)
}
