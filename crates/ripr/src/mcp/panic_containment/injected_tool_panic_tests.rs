use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ARMED: Mutex<BTreeSet<(PathBuf, String)>> = Mutex::new(BTreeSet::new());

/// Disarms on drop.
pub(in crate::mcp) struct Armed(PathBuf, String);

impl Drop for Armed {
    fn drop(&mut self) {
        if let Ok(mut armed) = ARMED.lock() {
            armed.remove(&(self.0.clone(), self.1.clone()));
        }
    }
}

pub(in crate::mcp) fn arm(root: &Path, tool: &str) -> Armed {
    if let Ok(mut armed) = ARMED.lock() {
        armed.insert((root.to_path_buf(), tool.to_string()));
    }
    Armed(root.to_path_buf(), tool.to_string())
}

pub(in crate::mcp) fn fire(root: Option<&Path>, tool: &str) {
    let due = root.is_some_and(|root| {
        ARMED
            .lock()
            .map(|armed| armed.contains(&(root.to_path_buf(), tool.to_string())))
            .unwrap_or(false)
    });
    if due {
        std::panic::resume_unwind(Box::new("injected MCP tool handler panic (#11116)"));
    }
}
