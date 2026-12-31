use std::cell::RefCell;
use std::path::{Path, PathBuf};

type Hook = (PathBuf, Box<dyn FnMut()>);
thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Run `hook` once after the next hashing read of `root` on this thread.
pub(super) fn install(root: &Path, hook: impl FnMut() + 'static) {
    HOOK.with(|slot| *slot.borrow_mut() = Some((root.into(), Box::new(hook))));
}

pub(super) fn run(root: &Path) {
    let hook = HOOK.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|(path, _)| path == root) {
            slot.take()
        } else {
            None
        }
    });
    if let Some((_, mut hook)) = hook {
        hook();
    }
}

thread_local! {
    static BEFORE_STORE: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Run `hook` once after the next classified walk of `root` on this thread
/// has its result in memory and before it decides whether to store it, so a
/// test can change the workspace exactly where an edit during the walk would.
pub(super) fn install_before_store(root: &Path, hook: impl FnMut() + 'static) {
    BEFORE_STORE.with(|slot| *slot.borrow_mut() = Some((root.into(), Box::new(hook))));
}

pub(super) fn run_before_store(root: &Path) {
    let hook = BEFORE_STORE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|(path, _)| path == root) {
            slot.take()
        } else {
            None
        }
    });
    if let Some((_, mut hook)) = hook {
        hook();
    }
}

thread_local! {
    static BEFORE_EVIDENCE: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Run `hook` once after the next classified index of `root` on this thread
/// is built and before any evidence reads from it, so a test can change what
/// the analysis reads after the key was taken.
pub(super) fn install_before_evidence(root: &Path, hook: impl FnMut() + 'static) {
    BEFORE_EVIDENCE.with(|slot| *slot.borrow_mut() = Some((root.into(), Box::new(hook))));
}

pub(super) fn run_before_evidence(root: &Path) {
    let hook = BEFORE_EVIDENCE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|(path, _)| path == root) {
            slot.take()
        } else {
            None
        }
    });
    if let Some((_, mut hook)) = hook {
        hook();
    }
}
