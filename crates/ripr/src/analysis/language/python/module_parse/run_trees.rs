//! The larger modules one diff run has parsed, shared by all its threads.
//!
//! Several steps of a run each read the same files on the rayon workers: the
//! package exporters, the method lookup, the files that a changed class may be
//! rewritten in. The per-thread memo cannot serve them, because the next step hands a
//! file to another worker. In a check of two transformers releases the steps
//! parsed 189 MB of text for 57 MB of distinct files.
//!
//! The store belongs to one run: [`RunTrees::begin`] makes it on the thread
//! that runs the analysis, and a parallel step passes it on with a
//! [`Handoff`]. A step that does not is served by the per-thread memo, with
//! the same answers. Nothing is evicted: once [`KEPT_SOURCE_BYTES`] are held,
//! further texts are left to the memo.

use super::{MEMO_TEXT_BYTES, SharedModuleParse, parse_module_uncached};
use crate::analysis::cancellation::{
    AnalysisCancellationToken, current_token, with_optional_token,
};
use crate::analysis::syntax::WordHasher;
use rustpython_parser::ast::Mod;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Most source bytes one run keeps parsed. A tree takes about seven times its
/// source.
const KEPT_SOURCE_BYTES: usize = 32 * 1024 * 1024;

/// Texts shorter than this are left to the per-thread memo: they are cheap to
/// parse, and most are not files but single statements.
const SMALLEST_KEPT_TEXT: usize = 1024;

const SHARDS: usize = 16;

type Slot = Arc<OnceLock<SharedModuleParse>>;
type Texts = HashMap<String, Slot, BuildHasherDefault<WordHasher>>;

/// The parsed modules of one run, by full source text.
#[derive(Default)]
pub(in crate::analysis::language::python) struct RunTrees {
    shards: [Mutex<Texts>; SHARDS],
    source_bytes: AtomicUsize,
    /// Questions asked of the store, and the parses they caused.
    #[cfg(test)]
    asked: AtomicUsize,
    #[cfg(test)]
    parsed: AtomicUsize,
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<RunTrees>>> = const { RefCell::new(None) };
}

impl RunTrees {
    /// A new store, used by this thread until the returned guard is dropped.
    pub(in crate::analysis::language::python) fn begin() -> InUse {
        InUse::of(Some(Arc::default()))
    }

    /// The slot of `source`; `None` when the store is full and lacks it.
    fn slot(&self, source: &str) -> Option<Slot> {
        let hash = BuildHasherDefault::<WordHasher>::default().hash_one(source);
        // The map takes its buckets from the low bits.
        let shard = self.shards.get((hash >> 32) as usize % SHARDS)?;
        let mut texts = shard.lock().ok()?;
        if let Some(slot) = texts.get(source) {
            return Some(Arc::clone(slot));
        }
        let kept = self.source_bytes.fetch_add(source.len(), Ordering::Relaxed);
        if kept.saturating_add(source.len()) > KEPT_SOURCE_BYTES {
            self.source_bytes.fetch_sub(source.len(), Ordering::Relaxed);
            return None;
        }
        let slot = Slot::default();
        texts.insert(source.to_string(), Arc::clone(&slot));
        Some(slot)
    }
}

/// The parse of `source` kept by this thread's run, made now if the run has
/// none. `None` when no run is active here or the run does not keep this text.
pub(super) fn parsed(path: &Path, source: &str) -> Option<SharedModuleParse> {
    if !(SMALLEST_KEPT_TEXT..=MEMO_TEXT_BYTES).contains(&source.len()) {
        return None;
    }
    let trees = CURRENT.with(|current| current.borrow().clone())?;
    #[cfg(test)]
    trees.asked.fetch_add(1, Ordering::Relaxed);
    let slot = trees.slot(source)?;
    // Outside the shard's lock: only a thread that wants this same text waits.
    let parse = || {
        #[cfg(test)]
        trees.parsed.fetch_add(1, Ordering::Relaxed);
        parse_module_uncached(path, source).map(Arc::<Mod>::new)
    };
    Some(slot.get_or_init(parse).clone())
}

/// Restores the thread's previous store when dropped.
pub(in crate::analysis::language::python) struct InUse {
    previous: Option<Arc<RunTrees>>,
}

impl InUse {
    fn of(trees: Option<Arc<RunTrees>>) -> Self {
        Self {
            previous: CURRENT.with(|current| current.replace(trees)),
        }
    }

    /// Ends the use and returns the store, so the caller can free it.
    pub(in crate::analysis::language::python) fn end(self) -> Option<Arc<RunTrees>> {
        CURRENT.with(|current| current.borrow().clone())
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        let previous = self.previous.take();
        // Freed outside the borrow.
        let _ended = CURRENT.with(|current| current.replace(previous));
    }
}

/// What a worker needs from the thread that gives it work: the cancellation
/// token and the run's parsed modules.
pub(in crate::analysis::language::python) struct Handoff {
    token: Option<AnalysisCancellationToken>,
    trees: Option<Arc<RunTrees>>,
}

impl Handoff {
    pub(in crate::analysis::language::python) fn from_this_thread() -> Self {
        Self {
            token: current_token(),
            trees: CURRENT.with(|current| current.borrow().clone()),
        }
    }

    /// Runs `work` on a worker as part of the run that made the hand-off.
    pub(in crate::analysis::language::python) fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        let _in_use = InUse::of(self.trees.clone());
        with_optional_token(self.token.as_ref(), work)
    }
}

#[cfg(test)]
mod tests;
