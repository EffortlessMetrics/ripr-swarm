use std::cell::RefCell;

thread_local! {
    static PINNED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub(super) fn overridden() -> Option<Vec<String>> {
    PINNED.with(|pinned| pinned.borrow().clone())
}

/// Restores the previous pin on drop, so a panicking body cannot leak
/// its pin to a later test on a reused thread.
struct Restore(Option<Vec<String>>);

impl Drop for Restore {
    fn drop(&mut self) {
        let previous = self.0.take();
        PINNED.with(|pinned| *pinned.borrow_mut() = previous);
    }
}

/// Runs `body` with the dirty premise pinned to `files` on this thread.
pub(crate) fn with_pinned_premise<T>(files: Vec<String>, body: impl FnOnce() -> T) -> T {
    let _restore = Restore(PINNED.with(|pinned| pinned.replace(Some(files))));
    body()
}
