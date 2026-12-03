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
