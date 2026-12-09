use std::cell::Cell;

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
}

pub(in crate::analysis) fn record_file_read() {
    READS.with(|reads| reads.set(reads.get().saturating_add(1)));
}

pub(in crate::analysis) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
    READS.with(|reads| reads.set(0));
    let result = work();
    (result, READS.with(Cell::get))
}
