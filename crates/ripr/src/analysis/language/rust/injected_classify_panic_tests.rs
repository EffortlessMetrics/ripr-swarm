use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ARMED: Mutex<BTreeSet<(PathBuf, PathBuf)>> = Mutex::new(BTreeSet::new());

/// Disarms on drop.
pub(crate) struct Armed(PathBuf, PathBuf);

impl Drop for Armed {
    fn drop(&mut self) {
        if let Ok(mut armed) = ARMED.lock() {
            armed.remove(&(self.0.clone(), self.1.clone()));
        }
    }
}

pub(crate) fn arm(root: &Path, file: &Path) -> Armed {
    let key = (root.to_path_buf(), file.to_path_buf());
    if let Ok(mut armed) = ARMED.lock() {
        armed.insert(key.clone());
    }
    Armed(key.0, key.1)
}

pub(super) fn fire(root: &Path, file: &Path) {
    let due = ARMED
        .lock()
        .map(|armed| armed.contains(&(root.to_path_buf(), file.to_path_buf())))
        .unwrap_or(false);
    if due {
        std::panic::resume_unwind(Box::new("injected classify panic (#11116)"));
    }
}
