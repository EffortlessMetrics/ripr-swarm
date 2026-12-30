//! Parses shared by the threads of one check or MCP session (#11613, #21685).
//!
//! Each whole-workspace pass of a Rust check (the macro-site scans, the module
//! graph, the source snapshots, the declaration readers) reads the same files
//! on the worker pool, and the per-thread memo holds only four texts. A warm
//! check of zed parsed 194 MB of source for 25 MB of distinct texts.
//!
//! A thread that misses its own memo asks here before it parses. An entry is
//! found by a hash and served only when the whole text is equal, so a hit is
//! the parse a fresh call would return. A repeated parse is kept while its
//! first read is still remembered. Most texts of a cold run are parsed once,
//! so their trees would only take memory. Dropping the last
//! [`SharedParseScope`] frees all entries.

use super::WordHasher;
use ra_ap_syntax::{Parse, SourceFile};
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Source bytes kept at most. A syntax tree takes several times its text, so
/// this bounds the store to a few hundred megabytes. A full store keeps what
/// it holds: the passes read the files in one order, and replacing the oldest
/// entry would drop each file just before the next pass asks for it.
const MAX_SOURCE_BYTES: usize = 24 * 1024 * 1024;

/// Shorter texts (test bodies, rewritten snippets) parse faster than the
/// threads can take turns here.
pub(super) const MIN_TEXT_BYTES: usize = 1024;

struct Entry {
    source: Arc<str>,
    parse: Parse<SourceFile>,
    error_count: usize,
}

#[derive(Default)]
struct Store {
    scopes: usize,
    source_bytes: usize,
    parsed_once: HashSet<u64>,
    prior_reads: HashSet<u64>,
    entries: HashMap<u64, Entry>,
}

/// The store itself. One per process serves the analyzer; tests make their own.
struct SharedParses(Mutex<Option<Store>>);

static SHARED: SharedParses = SharedParses(Mutex::new(None));

/// Keeps the shared parses alive. Runs that overlap in one process share them.
#[must_use = "the shared parses are dropped with the last scope"]
pub(crate) struct SharedParseScope<'a>(&'a SharedParses);

pub(crate) fn share_parses() -> SharedParseScope<'static> {
    SHARED.enter()
}

/// `parse`'s result for `text`, from the store when another call of the run
/// left it there.
pub(super) fn parse_shared(
    text: &str,
    parse: impl FnOnce(&str) -> (Parse<SourceFile>, usize),
) -> (Parse<SourceFile>, usize) {
    SHARED.parse(text, parse)
}

impl SharedParses {
    /// The store is a memo of pure results, so one left by a panicking thread
    /// is still correct.
    fn lock(&self) -> MutexGuard<'_, Option<Store>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enter(&self) -> SharedParseScope<'_> {
        self.lock().get_or_insert_default().scopes += 1;
        SharedParseScope(self)
    }

    fn parse(
        &self,
        text: &str,
        parse: impl FnOnce(&str) -> (Parse<SourceFile>, usize),
    ) -> (Parse<SourceFile>, usize) {
        if text.len() < MIN_TEXT_BYTES || self.lock().is_none() {
            return parse(text);
        }
        let hash = text_hash(text);
        if let Some(found) = self.find(hash, text) {
            return found;
        }
        let (parse, error_count) = parse(text);
        if let Some(open) = self.lock().as_mut() {
            open.keep(hash, text, &parse, error_count);
        }
        (parse, error_count)
    }

    fn find(&self, hash: u64, text: &str) -> Option<(Parse<SourceFile>, usize)> {
        let (source, parse, error_count) = {
            let store = self.lock();
            let entry = store.as_ref()?.entries.get(&hash)?;
            (
                Arc::clone(&entry.source),
                entry.parse.clone(),
                entry.error_count,
            )
        };
        // The texts are compared after the lock is released.
        (*source == *text).then_some((parse, error_count))
    }
}

impl Drop for SharedParseScope<'_> {
    fn drop(&mut self) {
        let ended = {
            let mut store = self.0.lock();
            match store.as_mut() {
                Some(open) if open.scopes > 1 => {
                    open.scopes -= 1;
                    None
                }
                _ => store.take(),
            }
        };
        // The trees are freed after the lock is released.
        drop(ended);
    }
}

impl Store {
    /// Keeps `parse` when this is at least the second parse of its text and
    /// the store has room for it.
    fn keep(&mut self, hash: u64, text: &str, parse: &Parse<SourceFile>, error_count: usize) {
        if self.source_bytes + text.len() > MAX_SOURCE_BYTES || self.entries.contains_key(&hash) {
            return;
        }
        if !self.parsed_once.remove(&hash) && !self.prior_reads.remove(&hash) {
            // A session can see unbounded distinct edits. Keep two bounded
            // sets of first reads so a rollover between passes does not
            // forget the entire preceding pass. Held trees stay in place.
            if self.parsed_once.len() >= MAX_SOURCE_BYTES / MIN_TEXT_BYTES {
                self.prior_reads.clear();
                std::mem::swap(&mut self.prior_reads, &mut self.parsed_once);
            }
            self.parsed_once.insert(hash);
            return;
        }
        self.source_bytes += text.len();
        self.entries.insert(
            hash,
            Entry {
                source: Arc::from(text),
                parse: parse.clone(),
                error_count,
            },
        );
    }
}

fn text_hash(text: &str) -> u64 {
    let mut hasher = WordHasher::default();
    hasher.write(text.as_bytes());
    hasher.finish()
}

#[cfg(test)]
mod tests;
