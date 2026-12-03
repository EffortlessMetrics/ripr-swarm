use std::cell::RefCell;

thread_local! {
    static HOOK: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

pub(crate) fn install(hook: impl FnOnce() + 'static) {
    HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

pub(super) fn run() {
    if let Some(hook) = HOOK.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}
