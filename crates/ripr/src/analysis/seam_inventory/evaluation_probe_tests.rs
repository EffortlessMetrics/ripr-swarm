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

thread_local! {
    static AFTER_OBSERVE: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
}

pub(crate) fn on_next_observation(action: impl FnOnce() + 'static) {
    AFTER_OBSERVE.set(Some(Box::new(action)));
}

pub(crate) fn after_observe() {
    if let Some(action) = AFTER_OBSERVE.take() {
        action();
    }
}

/// A one-shot test action given the number of paths the pass captured.
type CapturedPathsAction = Box<dyn FnOnce(usize)>;

thread_local! {
    static BEFORE_OUTER_GUARD: Cell<Option<CapturedPathsAction>> = const { Cell::new(None) };
}

pub(crate) fn on_next_outer_guard(action: impl FnOnce(usize) + 'static) {
    BEFORE_OUTER_GUARD.set(Some(Box::new(action)));
}

pub(crate) fn before_outer_guard(captured_paths: usize) {
    if let Some(action) = BEFORE_OUTER_GUARD.take() {
        action(captured_paths);
    }
}

thread_local! {
    static STAGE_RECAPTURES: Cell<usize> = const { Cell::new(0) };
    static SUFFICIENT_RETURNS: Cell<usize> = const { Cell::new(0) };
    static BEFORE_STAGE_RECAPTURE: Cell<Option<CapturedPathsAction>> = const { Cell::new(None) };
}

pub(crate) fn record_sufficient_return() {
    SUFFICIENT_RETURNS.set(SUFFICIENT_RETURNS.get() + 1);
}

pub(crate) fn stage_counts() -> (usize, usize) {
    (STAGE_RECAPTURES.get(), SUFFICIENT_RETURNS.get())
}

pub(crate) fn on_next_stage_recapture(action: impl FnOnce(usize) + 'static) {
    BEFORE_STAGE_RECAPTURE.set(Some(Box::new(action)));
}

pub(crate) fn before_stage_recapture(captured: usize) {
    STAGE_RECAPTURES.set(STAGE_RECAPTURES.get() + 1);
    if let Some(action) = BEFORE_STAGE_RECAPTURE.take() {
        action(captured);
    }
}
