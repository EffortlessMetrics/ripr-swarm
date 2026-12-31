//! #21287: what a package-narrowed index leaves out.
//!
//! The default mode indexes the changed packages and their dependents, not the
//! whole workspace. A helper chain needs two things of the index: every file of
//! the callee's own package, and proof that no file left out declares the name.
//! This scope answers both. The names are read from the left-out files on first
//! use, as text: a word after `fn`, `struct` and the like is taken as declared
//! wherever it stands, which can only refuse a chain.

use super::RustIndex;
use crate::analysis::committed_source::{CommittedSourceOverlay, current_overlay, with_overlay};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

mod given_names;
pub(in crate::analysis) use given_names::is_given_to_a_macro;

/// Past these limits the left-out files stay unread and every chain stops, as
/// it did before.
const MAX_FILES: usize = 4_000;
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// Words that declare the identifier after them.
const DECLARING_WORDS: [&str; 10] = [
    "fn", "struct", "enum", "union", "trait", "type", "const", "static", "mod", "as",
];

/// Macros a chain reads as the standard ones.
const STANDARD_MACROS: [&str; 22] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
    "try",
];

/// The files a narrowed index did not take in.
pub(crate) struct PackageScope {
    root: PathBuf,
    overlay: Option<Arc<CommittedSourceOverlay>>,
    left_out: Vec<PathBuf>,
    /// Package roots with at least one file left out.
    partial_packages: BTreeSet<Option<String>>,
    declared: OnceLock<Option<Declared>>,
    /// The words of the macro calls in the indexed files.
    indexed_macro_call_words: OnceLock<BTreeSet<String>>,
}

/// The names the left-out files declare.
#[derive(Default)]
struct Declared {
    names: BTreeSet<String>,
    /// Those of a file that also holds the word `trait`: only such a name may
    /// be a trait's method.
    beside_a_trait: BTreeSet<String>,
    /// Whether one has a macro that declares an item under a name it is given,
    /// and the words of the macro calls the left-out files hold.
    macro_takes_a_name: bool,
    macro_call_words: BTreeSet<String>,
}

impl std::fmt::Debug for PackageScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackageScope")
            .field("left_out", &self.left_out.len())
            .field("partial_packages", &self.partial_packages)
            .finish()
    }
}

impl PackageScope {
    pub(crate) fn new(root: &Path, left_out: Vec<PathBuf>) -> Self {
        Self {
            root: root.to_path_buf(),
            overlay: current_overlay(),
            partial_packages: left_out
                .iter()
                .map(|file| crate::analysis::workspace::package_root(file))
                .collect(),
            left_out,
            declared: OnceLock::new(),
            indexed_macro_call_words: OnceLock::new(),
        }
    }

    /// Whether the index holds every file of the package `file` belongs to.
    pub(crate) fn holds_package_of(&self, file: &Path) -> bool {
        let package = crate::analysis::workspace::package_root(file);
        package.is_some() && !self.partial_packages.contains(&package)
    }

    /// Whether a left-out file declares `name`, or may.
    pub(crate) fn may_declare(&self, name: &str, index: &RustIndex) -> bool {
        let name = name.trim_start_matches("r#");
        self.declared().is_none_or(|declared| {
            declared.names.contains(name) || self.may_be_given(name, declared, index)
        })
    }

    /// Whether a left-out file may declare a trait with a method `name`.
    pub(crate) fn may_declare_in_trait(&self, name: &str, index: &RustIndex) -> bool {
        let name = name.trim_start_matches("r#");
        self.declared().is_none_or(|declared| {
            declared.beside_a_trait.contains(name) || self.may_be_given(name, declared, index)
        })
    }

    /// Whether a call hands `name` to a macro that declares what it is given.
    /// The call may stand in an indexed file.
    fn may_be_given(&self, name: &str, declared: &Declared, index: &RustIndex) -> bool {
        declared.macro_takes_a_name
            && (declared.macro_call_words.contains(name)
                || self
                    .indexed_macro_call_words
                    .get_or_init(|| given_names::indexed_macro_call_words(index))
                    .contains(name))
    }

    fn declared(&self) -> Option<&Declared> {
        self.declared
            .get_or_init(|| with_overlay(self.overlay.clone(), || self.read_declared()))
            .as_ref()
    }

    /// `None` when a file cannot be read, when there is too much to read, or
    /// when a macro in one may declare any name or hides a standard macro.
    fn read_declared(&self) -> Option<Declared> {
        if self.left_out.len() > MAX_FILES {
            return None;
        }
        let mut declared = Declared::default();
        let mut bytes_read = 0;
        for file in &self.left_out {
            let bytes =
                crate::analysis::committed_source::read_source_bytes(&self.root, file).ok()??;
            bytes_read += bytes.len();
            if bytes_read > MAX_BYTES {
                return None;
            }
            // A comment between `fn` and the name would stand for the name.
            let source =
                crate::analysis::language::mask_rust_comments(std::str::from_utf8(&bytes).ok()?);
            let mut names = BTreeSet::new();
            if !collect_declared(&source, &mut names) {
                return None;
            }
            if source.contains("trait") {
                declared.beside_a_trait.extend(names.iter().cloned());
            }
            declared.names.extend(names);
            declared.macro_takes_a_name |= given_names::declares_a_given_name(&source);
            if source.contains('!') {
                given_names::collect_macro_call_words(
                    &crate::analysis::language::mask_rust_comments_and_strings(&source),
                    &mut declared.macro_call_words,
                );
            }
        }
        Some(declared)
    }
}

/// Whether `name` is a macro of the standard library that declares no item.
pub(in crate::analysis) fn is_standard_macro(name: &str) -> bool {
    STANDARD_MACROS.contains(&name)
}

/// Adds the names `source` declares; `false` when it defines a macro under a
/// standard name, a macro that puts a name together (``fn [<get_ $name>]``,
/// `fn #name`), or an `include!`, since such a file may declare anything. A
/// name a macro is given (`fn $name`) is [`given_names`]'s.
fn collect_declared(source: &str, declared: &mut BTreeSet<String>) -> bool {
    let mut previous = "";
    let mut before_previous = "";
    let mut end = 0;
    for word in source
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
    {
        // `r#name` splits into `r` and `name`.
        let keyword = if previous == "r" {
            before_previous
        } else {
            previous
        };
        if keyword == "macro_rules" && STANDARD_MACROS.contains(&word) {
            return false;
        }
        let start = word.as_ptr() as usize - source.as_ptr() as usize;
        let between = source.get(end..start).unwrap_or_default().trim();
        end = start + word.len();
        if DECLARING_WORDS.contains(&keyword)
            && (between == "#" && previous != "r" || between.starts_with("[<"))
            || word == "include" && source[end..].trim_start().starts_with('!')
        {
            return false;
        }
        if (DECLARING_WORDS.contains(&keyword) || keyword == "macro_rules")
            && !declared.contains(word)
        {
            declared.insert(word.to_string());
        }
        before_previous = previous;
        previous = word;
    }
    true
}

#[cfg(test)]
mod tests;
