use super::LanguageId;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ARMED: Mutex<BTreeSet<(PathBuf, String)>> = Mutex::new(BTreeSet::new());

/// Disarms on drop.
pub(crate) struct Armed(PathBuf, String);

impl Drop for Armed {
    fn drop(&mut self) {
        if let Ok(mut armed) = ARMED.lock() {
            armed.remove(&(self.0.clone(), self.1.clone()));
        }
    }
}

pub(crate) fn arm(root: &Path, language: LanguageId) -> Armed {
    let key = (root.to_path_buf(), language.as_str().to_string());
    if let Ok(mut armed) = ARMED.lock() {
        armed.insert(key.clone());
    }
    Armed(key.0, key.1)
}

pub(super) fn fire(root: &Path, language: LanguageId) {
    let due = ARMED
        .lock()
        .map(|armed| armed.contains(&(root.to_path_buf(), language.as_str().to_string())))
        .unwrap_or(false);
    if due {
        std::panic::resume_unwind(Box::new("injected language adapter panic (#11132)"));
    }
}
