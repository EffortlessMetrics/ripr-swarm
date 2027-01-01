use std::collections::BTreeSet;
use std::sync::Mutex;

static ARMED: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

/// Disarms on drop.
pub(in crate::mcp) struct Armed(String, String);

impl Drop for Armed {
    fn drop(&mut self) {
        if let Ok(mut armed) = ARMED.lock() {
            armed.remove(&(self.0.clone(), self.1.clone()));
        }
    }
}

pub(in crate::mcp) fn arm(root_identity: &str, stage: &str) -> Armed {
    if let Ok(mut armed) = ARMED.lock() {
        armed.insert((root_identity.to_string(), stage.to_string()));
    }
    Armed(root_identity.to_string(), stage.to_string())
}

pub(super) fn fire(root_identity: Option<&str>, stage: &str) {
    let due = root_identity.is_some_and(|identity| {
        ARMED
            .lock()
            .map(|armed| armed.contains(&(identity.to_string(), stage.to_string())))
            .unwrap_or(false)
    });
    if due {
        std::panic::resume_unwind(Box::new("injected prepare_repair panic (#11116)"));
    }
}
