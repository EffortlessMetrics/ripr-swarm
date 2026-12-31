//! One reading of the constants and statics a separate test file declares
//! (#13577). A test's own body can be a view and still takes precedence.

use super::{declared_constant, follows_constant_keyword, initializer, is_word};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::sync_memo::SyncMemo;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

type FileSlots = BTreeMap<PathBuf, Arc<OnceLock<Declarations>>>;

#[derive(Clone, Debug, Default)]
pub(super) struct FileConstants(Arc<SyncMemo<FileSlots>>);

impl FileConstants {
    pub(super) fn get(&self, file: &PathBuf, source: &Arc<str>, name: &str) -> Option<String> {
        // The map lock protects only the slot. Workers reading different
        // files can build their tables concurrently.
        let slot = self.0.get_or_build(file, OnceLock::new);
        let declarations = slot.get_or_init(|| Declarations::read(source));
        if !Arc::ptr_eq(&declarations.source, source) {
            // Another index supplied a different allocation at this path.
            return declared_constant(source, name);
        }
        let at = *declarations.colons.get(name)?;
        initializer(declarations.masked.get(at..)?)
    }
}

#[derive(Debug)]
struct Declarations {
    source: Arc<str>,
    masked: String,
    colons: BTreeMap<String, usize>,
}

impl Declarations {
    fn read(source: &Arc<str>) -> Self {
        #[cfg(test)]
        FILE_SCANS.with(|count| count.set(count.get() + 1));
        let mut colons = BTreeMap::new();
        let mut masked = String::new();
        if source.contains("const") || source.contains("static") {
            let text = mask_comments_and_strings(source);
            // A mention is a whole word. Where declared_constant requires
            // whitespace before it and a colon after it, that colon selects
            // exactly one possible name. Visit them in source order.
            for (at, _) in text.match_indices(':') {
                let prefix = text[..at].trim_end();
                let before = prefix.trim_end_matches(is_word);
                if before.len() != prefix.len() && follows_constant_keyword(before) {
                    // Keep the first match, even for incomplete source. If
                    // there is no '=' after it, there is none after a later
                    // match either. Store offsets so initializers can overlap.
                    colons
                        .entry(prefix[before.len()..].to_owned())
                        .or_insert(at);
                }
            }
            if !colons.is_empty() {
                masked = text;
            }
        }
        Self {
            source: Arc::clone(source),
            masked,
            colons,
        }
    }
}

#[cfg(test)]
thread_local! {
    static FILE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
