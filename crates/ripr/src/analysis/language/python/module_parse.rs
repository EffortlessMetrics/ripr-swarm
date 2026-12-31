//! Per-thread memo of Python module parses (#17677).
//!
//! Classification asks the same module text one question per (seam, related
//! test, oracle), and each question parsed the whole file again: a
//! five-function diff over two small files ran 123 full parses in one
//! `ripr check`. The memo keeps the
//! parse result keyed by the full source text (equality, never a hash alone),
//! so a hit is exactly what a fresh parse would return. `rustpython_parser`
//! trees are immutable once built and the parse result does not depend on the
//! path (the error text names only the byte offset), so sharing one tree
//! between callers is observationally identical to reparsing.
//!
//! The memo is thread-local and bounded, so a whole-workspace sweep that reads
//! every file once only pays a key copy per file and never contends on a
//! process-wide lock (a process-wide cache thrashed on such sweeps, #15333).
//! It is cleared, not evicted entry by entry, when it would exceed its entry
//! or source-byte budget. A tree takes about seven times its source bytes
//! (measured on CPython's `argparse.py`, `typing.py` and `json/decoder.py`),
//! so a full memo holds about 2 MiB of keys and 14 MiB of trees per thread.
//! Long-lived threads (each rayon worker, the editor analysis thread) keep
//! theirs between runs, so the process-wide ceiling is that times the number
//! of threads that parse Python.

use super::parse_budget::nesting_budget_reason;
use rustpython_parser::{Mode, ast::Mod, parse};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::path::Path;
use std::rc::Rc;

/// The shared result of one module parse: the tree, or the refusal text.
pub(super) type SharedModuleParse = Result<Rc<Mod>, String>;

/// Most texts the memo holds on one thread before it is cleared.
const MEMO_ENTRIES: usize = 256;

/// Most source bytes the memo keys hold on one thread before it is cleared.
const MEMO_SOURCE_BYTES: usize = 2 * 1024 * 1024;

/// Texts larger than this bypass the memo (parsed on every call).
const MEMO_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Default)]
struct ModuleParseMemo {
    entries:
        HashMap<String, SharedModuleParse, BuildHasherDefault<crate::analysis::syntax::WordHasher>>,
    source_bytes: usize,
}

thread_local! {
    static MODULE_PARSE_MEMO: RefCell<ModuleParseMemo> = RefCell::new(ModuleParseMemo::default());
}

/// Parse `source` as a Python module once per thread and share the result.
///
/// Refuses (as `Err`) a text over the nesting budget, a syntax error, or a
/// parse that is not a module, exactly as an unmemoized parse would.
pub(super) fn parse_module_shared(path: &Path, source: &str) -> SharedModuleParse {
    if source.len() > MEMO_TEXT_BYTES {
        return parse_module_uncached(path, source).map(Rc::new);
    }
    if let Some(hit) = MODULE_PARSE_MEMO.with(|memo| memo.borrow().entries.get(source).cloned()) {
        return hit;
    }
    // Parse outside the borrow: nothing in the parse re-enters the memo, but
    // a borrow held across it would turn any future re-entry into a panic.
    let parsed = parse_module_uncached(path, source).map(Rc::new);
    MODULE_PARSE_MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.entries.len() >= MEMO_ENTRIES
            || memo.source_bytes.saturating_add(source.len()) > MEMO_SOURCE_BYTES
        {
            memo.entries.clear();
            memo.source_bytes = 0;
        }
        memo.source_bytes = memo.source_bytes.saturating_add(source.len());
        memo.entries.insert(source.to_string(), parsed.clone());
    });
    parsed
}

/// The real parse: the nesting budget first, then `rustpython_parser`.
fn parse_module_uncached(path: &Path, source: &str) -> Result<Mod, String> {
    if let Some(reason) = nesting_budget_reason(source) {
        return Err(reason);
    }
    crate::analysis::work_counts::record_python_module_parse();
    #[cfg(test)]
    UNCACHED_PARSES.with(|count| count.set(count.get() + 1));
    let source_path = path.to_string_lossy();
    let module = parse(source, Mode::Module, source_path.as_ref())
        .map_err(|err| format!("parse_error: {err}"))?;
    match module {
        Mod::Module(_) => Ok(module),
        _ => Err("parse_error: expected Python module; fix the Python syntax error in the changed file and rerun".to_string()),
    }
}

/// Real `rustpython_parser` module parses on this thread (memo misses that
/// passed the nesting budget).
#[cfg(test)]
pub(super) fn uncached_module_parses() -> usize {
    UNCACHED_PARSES.with(std::cell::Cell::get)
}

/// Records one owned copy of the tree of `source`.
#[cfg(test)]
pub(super) fn record_tree_copy(source: &str) {
    COPIED_TREE_BYTES.with(|bytes| bytes.set(bytes.get() + source.len()));
}

/// The text bytes behind every tree this thread has copied.
#[cfg(test)]
pub(super) fn copied_tree_bytes() -> usize {
    COPIED_TREE_BYTES.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    static UNCACHED_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static COPIED_TREE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "module_parse_tests.rs"]
mod tests;
