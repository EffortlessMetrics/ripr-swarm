//! Process-lifetime memo of whole-file assertion readings for long-lived
//! servers (#13754).
//!
//! [`owner_pin_assertions_with_default_features`](super::owner_pin_assertions_with_default_features)
//! parses one file's text and walks every test in it. Classifying a single
//! changed line asks for the reading of each related test file and of each
//! module-parent file on the way to it, and an editor save asks again for the
//! same unchanged files: about a quarter of the classification time of a
//! save in this repository. `ripr lsp` keeps each reading in memory and
//! serves it to a later save; `ripr mcp` serves it to a later refresh
//! (#21685).
//!
//! A stale reading is impossible by construction. The reading is a pure
//! function of its five arguments: it takes no path, reads no index, file or
//! environment, the scan scopes it uses are entered inside the call, and the
//! thread-local caches that outlive the call are keyed by text or by parse
//! tree. A
//! hit requires the text to compare equal byte for byte and every other
//! argument to compare equal by value; the hash only picks the bucket.
//!
//! This rests on one precondition: no caller holds one of those scan scopes
//! while it asks. The scopes are re-entrant per thread, so a reading made
//! under a live outer scope would share that scope's answers and would not
//! be a function of its arguments alone. Only the reading itself enters
//! them, and it never asks for a whole-file reading through this memo.
//!
//! The memo is off unless the process enables it: `ripr lsp` and `ripr mcp`
//! do, one-shot commands and tests do not, so they read every file as
//! before.

use super::OwnerPinAssertions;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Charged bytes above which the memo is cleared before the next insert:
/// each entry is charged its text plus the size of its reading. A reading
/// can be far larger than its text (every test that borrows a helper's
/// assertions holds the helper's text), so the text alone would not bound
/// the memo. An entry over the limit by itself is not remembered.
const MAX_BYTES: usize = 256 * 1024 * 1024;

/// Remembered readings above which the memo is cleared before the next
/// insert. An edited file leaves its earlier readings behind; the clear
/// drops them.
const MAX_ENTRIES: usize = 20_000;

struct Entry {
    source: Box<str>,
    trusted: Vec<String>,
    matches_context: bool,
    default_features: Option<BTreeSet<String>>,
    settled_crates: Vec<&'static str>,
    reading: Arc<OwnerPinAssertions>,
    /// What this entry was charged against the byte limit.
    #[cfg(test)]
    charged: usize,
}

/// Counts the bytes a print writes without keeping them.
struct Printed(usize);

impl std::fmt::Write for Printed {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0 = self.0.saturating_add(text.len());
        Ok(())
    }
}

/// The bytes one remembered reading of `source` is charged: the text copy
/// plus the reading's printed size, which counts every string and key it
/// holds at least once. A charge, not a measure of heap use. A reading
/// whose print fails is charged more than any limit, so it is not
/// remembered.
fn charge(source: &str, reading: &OwnerPinAssertions) -> usize {
    use std::fmt::Write as _;
    let mut printed = Printed(0);
    if write!(printed, "{reading:?}").is_err() {
        return usize::MAX;
    }
    source.len().saturating_add(printed.0)
}

impl Entry {
    fn answers(
        &self,
        source: &str,
        trusted: &[&str],
        matches_context: bool,
        default_features: Option<&BTreeSet<String>>,
        settled_crates: &[&'static str],
    ) -> bool {
        self.matches_context == matches_context
            && self.default_features.as_ref() == default_features
            && self.settled_crates == settled_crates
            && self
                .trusted
                .iter()
                .map(String::as_str)
                .eq(trusted.iter().copied())
            && *self.source == *source
    }
}

#[derive(Default)]
struct State {
    by_hash: HashMap<u64, Vec<Arc<Entry>>>,
    entries: usize,
    bytes: usize,
}

/// Whole-file assertion readings by exact arguments.
pub(super) struct ProcessReadings {
    state: Mutex<State>,
    max_entries: usize,
    max_bytes: usize,
}

impl Default for ProcessReadings {
    fn default() -> Self {
        Self::with_limits(MAX_ENTRIES, MAX_BYTES)
    }
}

impl ProcessReadings {
    fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            state: Mutex::default(),
            max_entries,
            max_bytes,
        }
    }

    /// The reading of exactly these arguments, computed at most once while
    /// it stays remembered. `read` runs outside the lock; two threads that
    /// miss together both read, and the first insert is kept.
    pub(super) fn reading(
        &self,
        source: &str,
        trusted: &[&str],
        matches_context: bool,
        default_features: Option<&BTreeSet<String>>,
        settled_crates: &[&'static str],
        read: impl FnOnce() -> OwnerPinAssertions,
    ) -> Arc<OwnerPinAssertions> {
        let hash = bucket(source);
        let found = |state: &State| {
            // The first lookup's candidates leave the lock before any text
            // is compared; the recheck before an insert compares under it.
            state.by_hash.get(&hash).cloned().unwrap_or_default()
        };
        let answering = |candidates: Vec<Arc<Entry>>| {
            candidates.into_iter().find(|entry| {
                entry.answers(
                    source,
                    trusted,
                    matches_context,
                    default_features,
                    settled_crates,
                )
            })
        };
        // A poisoned lock is released before the fresh reading starts.
        let candidates = self.state.lock().ok().map(|state| found(&state));
        let Some(candidates) = candidates else {
            return Arc::new(read());
        };
        if let Some(entry) = answering(candidates) {
            crate::analysis::work_counts::record_process_assertion_reading_hit();
            return Arc::clone(&entry.reading);
        }
        let reading = Arc::new(read());
        let charged = charge(source, &reading);
        if charged > self.max_bytes {
            return reading;
        }
        let Ok(mut state) = self.state.lock() else {
            return reading;
        };
        if let Some(entry) = answering(found(&state)) {
            return Arc::clone(&entry.reading);
        }
        if state.entries >= self.max_entries || state.bytes.saturating_add(charged) > self.max_bytes
        {
            *state = State::default();
        }
        state.entries += 1;
        state.bytes = state.bytes.saturating_add(charged);
        state.by_hash.entry(hash).or_default().push(Arc::new(Entry {
            source: source.into(),
            trusted: trusted.iter().map(|name| (*name).to_string()).collect(),
            matches_context,
            default_features: default_features.cloned(),
            settled_crates: settled_crates.to_vec(),
            reading: Arc::clone(&reading),
            #[cfg(test)]
            charged,
        }));
        reading
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.state.lock().map_or(0, |state| state.entries)
    }

    /// The bytes charged now, and the sum over the entries held: equal
    /// unless the accounting drifted.
    #[cfg(test)]
    fn charged(&self) -> (usize, usize) {
        self.state.lock().map_or((0, 0), |state| {
            let held = state
                .by_hash
                .values()
                .flatten()
                .map(|entry| entry.charged)
                .sum();
            (state.bytes, held)
        })
    }
}

/// The bucket of `source`. Only a shortcut to the candidates: a hit compares
/// the text itself.
fn bucket(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

static PROCESS_READINGS: std::sync::LazyLock<ProcessReadings> =
    std::sync::LazyLock::new(ProcessReadings::default);
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn on the process memo for the rest of this process. Called once by
/// `ripr lsp` and by `ripr mcp` before they serve.
pub(crate) fn enable_process_assertion_readings() {
    ENABLED.store(true, Ordering::Release);
}

/// `read`'s result through `memo` when there is one, and `read()` itself
/// otherwise: the one route
/// [`owner_pin_assertions_with_default_features`](super::owner_pin_assertions_with_default_features)
/// takes.
pub(super) fn reading_through(
    memo: Option<&ProcessReadings>,
    source: &str,
    trusted: &[&str],
    matches_context: bool,
    default_features: Option<&BTreeSet<String>>,
    settled_crates: &[&'static str],
    read: impl FnOnce() -> OwnerPinAssertions,
) -> OwnerPinAssertions {
    match memo {
        Some(memo) => OwnerPinAssertions::clone(&memo.reading(
            source,
            trusted,
            matches_context,
            default_features,
            settled_crates,
            read,
        )),
        None => read(),
    }
}

/// The process memo, when this process enabled it.
pub(super) fn process_readings() -> Option<&'static ProcessReadings> {
    ENABLED.load(Ordering::Acquire).then(|| &*PROCESS_READINGS)
}

#[cfg(test)]
mod tests;
