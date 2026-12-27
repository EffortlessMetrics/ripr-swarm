use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

type Sink = Option<Arc<AtomicU64>>;

thread_local! {
    static SINK: RefCell<Sink> = const { RefCell::new(None) };
}

/// Bump this thread's sink, if any, and return it for the worker.
pub(crate) fn record() -> Sink {
    let sink = SINK.with(|slot| slot.borrow().clone());
    if let Some(counter) = &sink {
        counter.fetch_add(1, Ordering::Relaxed);
    }
    sink
}

/// Restores the thread's previous sink when dropped.
pub(crate) struct Entered(Sink);

impl Drop for Entered {
    fn drop(&mut self) {
        let previous = self.0.take();
        SINK.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Install `sink` on this thread (a parse worker running a job).
pub(crate) fn enter(sink: Sink) -> Entered {
    Entered(SINK.with(|slot| slot.replace(sink)))
}

/// Run `f` with a fresh sink and return its result with the parse jobs it
/// caused on this thread and on the workers it used.
pub(crate) fn count<R>(f: impl FnOnce() -> R) -> (R, u64) {
    let counter = Arc::new(AtomicU64::new(0));
    let entered = enter(Some(Arc::clone(&counter)));
    let value = f();
    drop(entered);
    (value, counter.load(Ordering::Relaxed))
}
