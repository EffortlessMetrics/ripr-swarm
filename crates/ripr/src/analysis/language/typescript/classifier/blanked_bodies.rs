//! #20787: a test file's text with its test bodies blanked, derived once.
//!
//! The "does the file name the owner outside its tests" readers ran once per
//! related test, and each run counted every sibling body in the whole file
//! and rebuilt the file without it: tests x tests x file size, so one file
//! with 2 000 tests of the changed function took minutes. The blanked text
//! depends only on the file text and the bodies, so it is computed once and
//! shared by every test of the file. The reading is unchanged: a body that
//! does not occur exactly once refuses (blanking it would also blank its copy
//! outside the tests).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Entries kept before the cache is cleared; one per test file and body set.
const MAX_ENTRIES: usize = 256;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    file: PathBuf,
    /// Whether a leading strict directive is dropped first.
    after_strict_directive: bool,
    bodies_digest: u64,
    text_digest: u64,
}

struct Entry {
    /// The file text the entry was built from, compared in full so a digest
    /// collision cannot return another file's reading.
    text: Arc<str>,
    bodies: Vec<String>,
    blanked: Option<Arc<str>>,
}

fn cache() -> &'static Mutex<HashMap<Key, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn digest<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// `text` (after its strict directive when `after_strict_directive`) with
/// each of `bodies` removed, or `None` when some body does not occur exactly
/// once in `text`. Shared across calls for the same file, text and bodies.
pub(super) fn blanked_test_file(
    file: &Path,
    text: &str,
    bodies: &[&str],
    after_strict_directive: bool,
) -> Option<Arc<str>> {
    let key = Key {
        file: file.to_path_buf(),
        after_strict_directive,
        bodies_digest: digest(bodies),
        text_digest: digest(text),
    };
    if let Ok(cache) = cache().lock()
        && let Some(entry) = cache.get(&key)
        && *entry.text == *text
        && entry
            .bodies
            .iter()
            .map(String::as_str)
            .eq(bodies.iter().copied())
    {
        return entry.blanked.clone();
    }
    let blanked = compute(text, bodies, after_strict_directive).map(Arc::<str>::from);
    if let Ok(mut cache) = cache().lock() {
        if cache.len() >= MAX_ENTRIES {
            cache.clear();
        }
        cache.insert(
            key,
            Entry {
                text: Arc::from(text),
                bodies: bodies.iter().map(|body| (*body).to_string()).collect(),
                blanked: blanked.clone(),
            },
        );
    }
    blanked
}

fn compute(text: &str, bodies: &[&str], after_strict_directive: bool) -> Option<String> {
    if bodies.iter().any(|body| text.matches(body).count() != 1) {
        return None;
    }
    let mut source = if after_strict_directive {
        super::super::static_require_binding::after_strict_directive(text).to_owned()
    } else {
        text.to_owned()
    };
    for body in bodies {
        source = source.replace(body, "");
    }
    Some(source)
}

#[cfg(test)]
mod tests;
