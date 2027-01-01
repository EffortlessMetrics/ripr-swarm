use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::thread::ThreadId;

/// Initiating thread and path -> parses allowed to succeed first.
static ARMED: LazyLock<Mutex<HashMap<(ThreadId, PathBuf), usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Disarms the path when dropped.
pub(crate) struct Armed((ThreadId, PathBuf));

impl Drop for Armed {
    fn drop(&mut self) {
        if let Ok(mut armed) = ARMED.lock() {
            armed.remove(&self.0);
        }
    }
}

/// Panic on the worker for every parse of `path` after `allow` successes.
pub(crate) fn arm(path: &Path, allow: usize) -> Armed {
    let key = (std::thread::current().id(), path.to_path_buf());
    if let Ok(mut armed) = ARMED.lock() {
        armed.insert(key.clone(), allow);
    }
    Armed(key)
}

pub(super) fn fire(owner: ThreadId, path: &Path) {
    let due = match ARMED.lock() {
        Ok(mut armed) => match armed.get_mut(&(owner, path.to_path_buf())) {
            Some(0) => true,
            Some(remaining) => {
                *remaining -= 1;
                false
            }
            None => false,
        },
        Err(_) => false,
    };
    if due {
        std::panic::resume_unwind(Box::new("injected TypeScript parse worker panic (#11132)"));
    }
}
