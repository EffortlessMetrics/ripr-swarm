use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
pub(super) struct Counts {
    pub(super) constructed: usize,
    pub(super) destroyed: usize,
    pub(super) source_bytes: usize,
    pub(super) live_bytes: usize,
    pub(super) evidence_boundaries: Vec<usize>,
}
type Observer = (PathBuf, Arc<Mutex<Counts>>);
thread_local! {
    static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
}
pub(super) struct Guard(Option<Observer>);
impl Guard {
    pub(super) fn install(root: &Path) -> (Self, Arc<Mutex<Counts>>) {
        let counts = Arc::new(Mutex::new(Counts::default()));
        let previous = OBSERVER.with(|slot| slot.replace(Some((root.into(), counts.clone()))));
        (Self(previous), counts)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        OBSERVER.with(|slot| {
            let _ = slot.replace(self.0.take());
        });
    }
}
pub(in crate::analysis) struct Lease(Option<(Arc<Mutex<Counts>>, usize)>);
pub(in crate::analysis) fn constructed(root: &Path, bytes: usize) -> Lease {
    OBSERVER.with(|slot| {
        let slot = slot.borrow();
        let Some((_, counts)) = slot.as_ref().filter(|(path, _)| path == root) else {
            return Lease(None);
        };
        let mut state = counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.constructed += 1;
        state.source_bytes += bytes;
        state.live_bytes += bytes;
        Lease(Some((counts.clone(), bytes)))
    })
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some((counts, bytes)) = &self.0 {
            let mut state = counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.destroyed += 1;
            assert!(state.live_bytes >= *bytes, "source lease underflow");
            state.live_bytes -= bytes;
        }
    }
}
pub(super) fn observe_evidence_boundary() {
    OBSERVER.with(|slot| {
        if let Some((_, counts)) = &*slot.borrow() {
            let mut state = counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let live = state.live_bytes;
            state.evidence_boundaries.push(live);
        }
    });
}
