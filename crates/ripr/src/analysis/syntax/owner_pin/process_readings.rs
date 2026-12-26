//! Process-lifetime memo of whole-file assertion readings for long-lived
//! servers (#13754).
//!
//! [`owner_pin_assertions_with_default_features`](super::owner_pin_assertions_with_default_features)
//! parses one file's text and walks every test in it. Classifying a single
//! changed line asks for the reading of each related test file and of each
//! module-parent file on the way to it, and an editor save asks again for the
//! same unchanged files: about a quarter of the classification time of a
//! save in this repository. `ripr lsp` keeps each reading in memory and
//! serves it to a later save.
//!
//! A stale reading is impossible by construction. The reading is a pure
//! function of its four arguments: it takes no path, reads no index, file or
//! environment, the scan scopes it uses are entered inside the call, and the
//! thread-local caches that outlive the call are keyed by text or by parse
//! tree. A
//! hit requires the text to compare equal byte for byte and every other
//! argument to compare equal by value; the hash only picks the bucket.
//!
//! The memo is off unless the process enables it: `ripr lsp` does, one-shot
//! commands and tests do not, so they read every file as before.

use super::OwnerPinAssertions;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Remembered bytes above which the memo is cleared before the next insert:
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
    reading: Arc<OwnerPinAssertions>,
    /// What this entry was charged against the byte limit.
    charged: usize,
}

/// The bytes one remembered reading of `source` is charged: the text copy
/// plus the reading's printed size, which counts every string and key it
/// holds at least once.
fn charge(source: &str, reading: &OwnerPinAssertions) -> usize {
    source.len().saturating_add(format!("{reading:?}").len())
}

impl Entry {
    fn answers(
        &self,
        source: &str,
        trusted: &[&str],
        matches_context: bool,
        default_features: Option<&BTreeSet<String>>,
    ) -> bool {
        self.matches_context == matches_context
            && self.default_features.as_ref() == default_features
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
        read: impl FnOnce() -> OwnerPinAssertions,
    ) -> Arc<OwnerPinAssertions> {
        let hash = bucket(source);
        let found = |state: &State| {
            // The candidates leave the lock before any text is compared.
            state.by_hash.get(&hash).cloned().unwrap_or_default()
        };
        let answering = |candidates: Vec<Arc<Entry>>| {
            candidates
                .into_iter()
                .find(|entry| entry.answers(source, trusted, matches_context, default_features))
        };
        let candidates = match self.state.lock() {
            Ok(state) => found(&state),
            Err(_) => return Arc::new(read()),
        };
        if let Some(entry) = answering(candidates) {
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
            reading: Arc::clone(&reading),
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
/// `ripr lsp` before it serves.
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
    read: impl FnOnce() -> OwnerPinAssertions,
) -> OwnerPinAssertions {
    match memo {
        Some(memo) => OwnerPinAssertions::clone(&memo.reading(
            source,
            trusted,
            matches_context,
            default_features,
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
