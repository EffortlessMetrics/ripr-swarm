//! Process-lifetime memos of pure per-file readings for long-lived servers
//! (#13754).
//!
//! An editor save rebuilds the workspace index twice, and several index
//! passes parse one file's text for an answer that depends on nothing else:
//! the name scopes around a test, the file's `use .. as test` import. Every
//! save asked again for every unchanged file. `ripr lsp` keeps those answers
//! in memory. A reading that is as cheap as the lookup (a line scan) is not
//! worth keeping: a hit hashes and compares the whole text.
//!
//! The byte limit is an estimate, not a measurement: a text is charged its
//! length and an answer what its reading's cheap count says, so the memory
//! held can be a small multiple of the limit. It still grows only with the
//! texts read, and a clear drops every superseded text.
//!
//! A stale answer is impossible by construction. Each memo is used for one
//! reading that is a pure function of the file text and the lookup key; a
//! hit requires the text to compare equal byte for byte and the key to
//! compare equal by value. The hash only picks the bucket.
//!
//! The memos are off unless the process enables them: `ripr lsp` does,
//! one-shot commands do not, so they read every file as before. A test reads
//! through them only inside [`with_memos_enabled`].

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Charged bytes above which a memo is cleared before the next insert: each
/// text is charged its length once, and each answer what its reading says
/// it weighs.
const MAX_BYTES: usize = 128 * 1024 * 1024;

/// Remembered texts above which a memo is cleared before the next insert.
/// An edited file leaves its earlier text behind; the clear drops it.
const MAX_TEXTS: usize = 50_000;

struct Text<K, V> {
    hash: u64,
    source: Box<str>,
    answers: Mutex<HashMap<K, V>>,
}

struct State<K, V> {
    by_hash: HashMap<u64, Vec<Arc<Text<K, V>>>>,
    texts: usize,
    bytes: usize,
}

impl<K, V> Default for State<K, V> {
    fn default() -> Self {
        Self {
            by_hash: HashMap::new(),
            texts: 0,
            bytes: 0,
        }
    }
}

/// One remembered text's answers: what [`ProcessTextMemo::text`] hands out.
pub(crate) struct TextAnswers<K, V>(Arc<Text<K, V>>);

/// The answers of one pure reading, by exact text and key.
pub(crate) struct ProcessTextMemo<K, V> {
    state: Mutex<State<K, V>>,
    max_texts: usize,
    max_bytes: usize,
}

impl<K, V> Default for ProcessTextMemo<K, V> {
    fn default() -> Self {
        Self::with_limits(MAX_TEXTS, MAX_BYTES)
    }
}

impl<K, V> ProcessTextMemo<K, V> {
    fn with_limits(max_texts: usize, max_bytes: usize) -> Self {
        Self {
            state: Mutex::new(State::default()),
            max_texts,
            max_bytes,
        }
    }
}

impl<K: Eq + Hash + Clone, V: Clone> ProcessTextMemo<K, V> {
    /// The remembered entry of exactly `source`, remembering it when it is
    /// new. `None` when the text cannot be remembered (it alone exceeds the
    /// byte limit). A caller with several keys for one text takes the entry
    /// once, so the text is hashed and compared once and not per key.
    pub(crate) fn text(&self, source: &str) -> Option<TextAnswers<K, V>> {
        let hash = bucket(source);
        let mut state = self.state.lock().ok()?;
        let known = state
            .by_hash
            .get(&hash)
            .and_then(|texts| texts.iter().find(|text| *text.source == *source))
            .cloned();
        if let Some(text) = known {
            return Some(TextAnswers(text));
        }
        if source.len() > self.max_bytes {
            return None;
        }
        if state.texts >= self.max_texts
            || state.bytes.saturating_add(source.len()) > self.max_bytes
        {
            *state = State::default();
        }
        state.texts += 1;
        state.bytes = state.bytes.saturating_add(source.len());
        let text = Arc::new(Text {
            hash,
            source: source.into(),
            answers: Mutex::new(HashMap::new()),
        });
        state
            .by_hash
            .entry(hash)
            .or_default()
            .push(Arc::clone(&text));
        Some(TextAnswers(text))
    }

    /// The reading's answer for `key` in the text `text` was taken for,
    /// computed at most once while it stays remembered. `read` runs outside
    /// every lock; two threads that miss together both read, and both get
    /// the first insert. `weight` is what one answer is charged against the
    /// byte limit; an answer with no room left is returned and not kept.
    pub(crate) fn answer_in(
        &self,
        text: &TextAnswers<K, V>,
        key: &K,
        weight: impl FnOnce(&V) -> usize,
        read: impl FnOnce() -> V,
    ) -> V {
        let text = &text.0;
        if let Some(found) = text
            .answers
            .lock()
            .ok()
            .and_then(|answers| answers.get(key).cloned())
        {
            return found;
        }
        let answer = read();
        let charged = weight(&answer);
        let Ok(mut state) = self.state.lock() else {
            return answer;
        };
        // A clear since `text` was taken dropped the entry: an answer put in
        // it would be charged to texts that no longer hold it.
        let remembered = state
            .by_hash
            .get(&text.hash)
            .is_some_and(|texts| texts.iter().any(|known| Arc::ptr_eq(known, text)));
        if !remembered || charged > self.max_bytes.saturating_sub(state.bytes) {
            return answer;
        }
        let Ok(mut answers) = text.answers.lock() else {
            return answer;
        };
        if let Some(kept) = answers.get(key) {
            return kept.clone();
        }
        state.bytes = state.bytes.saturating_add(charged);
        answers.insert(key.clone(), answer.clone());
        answer
    }

    /// The reading's answer for exactly `source` and `key`: [`Self::text`]
    /// then [`Self::answer_in`], for a reading asked once per text.
    pub(crate) fn answer(
        &self,
        source: &str,
        key: &K,
        weight: impl FnOnce(&V) -> usize,
        read: impl FnOnce() -> V,
    ) -> V {
        match self.text(source) {
            Some(text) => self.answer_in(&text, key, weight, read),
            None => read(),
        }
    }

    /// Remembered texts and charged bytes.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, usize) {
        self.state
            .lock()
            .map_or((0, 0), |state| (state.texts, state.bytes))
    }
}

/// The bucket of `source`. Only a shortcut to the candidates: a hit compares
/// the text itself.
fn bucket(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn on the process text memos for the rest of this process. Called once
/// by `ripr lsp` before it serves.
pub(crate) fn enable_process_text_memos() {
    ENABLED.store(true, Ordering::Release);
}

/// `memo` when this process enabled the process text memos.
pub(crate) fn enabled<K, V>(
    memo: &'static std::sync::LazyLock<ProcessTextMemo<K, V>>,
) -> Option<&'static ProcessTextMemo<K, V>> {
    #[cfg(test)]
    if ENABLED_ON_THIS_THREAD.with(std::cell::Cell::get) {
        return Some(&**memo);
    }
    ENABLED.load(Ordering::Acquire).then(|| &**memo)
}

#[cfg(test)]
thread_local! {
    /// Set by [`with_memos_enabled`]: this thread reads through the process
    /// memos as an enabled process would.
    static ENABLED_ON_THIS_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `work` with this thread reading through the process text memos, so a
/// test can drive a reading's production route. The memos are shared with
/// every other test thread, which is sound because each answer is pure in
/// its text and key; a test must not count readings through this route.
#[cfg(test)]
pub(crate) fn with_memos_enabled<T>(work: impl FnOnce() -> T) -> T {
    /// Puts the flag back when `work` returns or unwinds, so a failing
    /// test leaves its thread as it found it.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ENABLED_ON_THIS_THREAD.with(|enabled| enabled.set(self.0));
        }
    }
    let _restore = Restore(ENABLED_ON_THIS_THREAD.with(|enabled| enabled.replace(true)));
    work()
}

/// A whole-file reading that is a pure function of the text alone, kept by
/// a long-lived server between index builds: `read`'s answer for exactly
/// `source` from `memo` when this process enabled the memos, and `read()`
/// itself otherwise. `weight` is what the answer is charged.
pub(crate) fn kept_by_text<V: Clone>(
    memo: &'static std::sync::LazyLock<ProcessTextMemo<(), V>>,
    source: &str,
    weight: impl FnOnce(&V) -> usize,
    read: impl FnOnce() -> V,
) -> V {
    answer_through(enabled(memo), source, &(), weight, read)
}

/// `read`'s answer through `memo` when there is one, and `read()` itself
/// otherwise, for a reading asked once per text. A reading with several
/// keys per text takes [`ProcessTextMemo::text`] once instead.
pub(crate) fn answer_through<K: Eq + Hash + Clone, V: Clone>(
    memo: Option<&ProcessTextMemo<K, V>>,
    source: &str,
    key: &K,
    weight: impl FnOnce(&V) -> usize,
    read: impl FnOnce() -> V,
) -> V {
    match memo {
        Some(memo) => memo.answer(source, key, weight, read),
        None => read(),
    }
}

#[cfg(test)]
mod tests;
