use std::cell::Cell;

thread_local! {
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static HIGH_WATER: Cell<usize> = const { Cell::new(0) };
}

#[derive(Default)]
pub(in crate::analysis::facts) struct Charge(usize);

impl Charge {
    pub(in crate::analysis::facts) fn add(&mut self, bytes: usize) {
        self.0 += bytes;
        let live = LIVE.with(|live| {
            live.set(live.get() + bytes);
            live.get()
        });
        HIGH_WATER.with(|high| high.set(high.get().max(live)));
    }

    pub(in crate::analysis::facts) fn bytes(&self) -> usize {
        self.0
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        LIVE.with(|live| live.set(live.get().saturating_sub(self.0)));
    }
}

/// Reset, run `work` on this thread, and return its result with the
/// observed high-water mark of live streamed bytes.
pub(crate) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
    HIGH_WATER.with(|high| high.set(LIVE.with(Cell::get)));
    let result = work();
    (result, HIGH_WATER.with(Cell::get))
}
