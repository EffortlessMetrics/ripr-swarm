//! Process-lifetime memo of per-file parse facts for long-lived servers.
//!
//! A warm disk lookup still decodes the entry and verifies its payload.
//! `ripr lsp` and `ripr mcp` keep the last parse facts per path in memory.
//! Each index still reads current file bytes, hashes them and derives roles
//! and test evidence for its own scope.
//!
//! A hit requires the same native path spelling and exactly the same Rust
//! source reading, including BOM and CRLF normalization. Undecodable bytes
//! always take the disk path. One-shot commands leave the memo off.

use super::FileFacts;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Budget for retained source text. Facts add memory beyond these bytes.
const MAX_SOURCE_BYTES: usize = 512 * 1024 * 1024;

/// Remembered paths above which the memo is cleared before the next insert.
const MAX_ENTRIES: usize = 50_000;

/// The latest parse facts per workspace-relative path.
pub(crate) struct ProcessFactMemo {
    state: Mutex<MemoState>,
}

struct MemoState {
    by_path: BTreeMap<OsString, Arc<FileFacts>>,
    source_bytes: usize,
}

impl ProcessFactMemo {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(MemoState {
                by_path: BTreeMap::new(),
                source_bytes: 0,
            }),
        }
    }

    /// The remembered facts for `path` when `bytes` yield the same parser input.
    pub(crate) fn lookup(&self, path: &Path, bytes: &[u8]) -> Option<FileFacts> {
        let remembered = {
            let state = self.state.lock().ok()?;
            Arc::clone(state.by_path.get(path.as_os_str())?)
        };
        // The copy runs outside the lock so parallel lookups do not queue.
        read_from(&remembered.source, bytes).then(|| FileFacts::clone(&remembered))
    }

    /// Remember `facts` as the parse of `bytes` at `path`, replacing any
    /// facts for an earlier version of the file.
    pub(crate) fn remember(&self, path: &Path, bytes: &[u8], facts: &FileFacts) {
        let path = path.as_os_str();
        let len = facts.source.len();
        if len > MAX_SOURCE_BYTES
            || facts.path.as_os_str() != path
            || !read_from(&facts.source, bytes)
        {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if let Some(previous) = state.by_path.remove(path) {
            state.source_bytes = state.source_bytes.saturating_sub(previous.source.len());
        }
        if state.by_path.len() >= MAX_ENTRIES
            || state.source_bytes.saturating_add(len) > MAX_SOURCE_BYTES
        {
            state.by_path.clear();
            state.source_bytes = 0;
        }
        state.source_bytes += len;
        state
            .by_path
            .insert(path.to_owned(), Arc::new(facts.clone()));
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.state.lock().map_or(0, |state| state.by_path.len())
    }
}

static PROCESS_FACT_MEMO: ProcessFactMemo = ProcessFactMemo::new();
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn on the process memo for the rest of this process. Called once by
/// `ripr lsp` or `ripr mcp` before it serves.
pub(crate) fn enable_process_fact_memo() {
    ENABLED.store(true, Ordering::Release);
}

/// The process memo, when this process enabled it.
pub(super) fn process_fact_memo() -> Option<&'static ProcessFactMemo> {
    ENABLED
        .load(Ordering::Acquire)
        .then_some(&PROCESS_FACT_MEMO)
}

#[cfg(test)]
mod tests;

/// Whether `source` is the index's reading of `bytes`. A CRLF file is indexed
/// as LF (#14230), so a byte comparison would never serve one from the memo;
/// an undecodable file never matches, since two different invalid byte runs
/// decode to the same replacement text.
fn read_from(source: &str, bytes: &[u8]) -> bool {
    // Even equal raw bytes can lose another BOM or CR on a fresh reading.
    let read = super::build::rust_source_text(bytes);
    !read.not_utf8 && read.text == source
}
