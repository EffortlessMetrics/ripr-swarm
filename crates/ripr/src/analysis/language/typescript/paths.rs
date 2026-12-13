//! Path utilities for the TypeScript preview adapter.

use super::*;

/// A TypeScript/JavaScript source text with a line index built once per
/// source.
///
/// Owner, oracle and test extraction ask for the line of many oxc spans in
/// the same file. Counting newlines from byte 0 on every lookup made
/// extraction O(nodes x file length); this index answers each lookup by
/// binary search instead. It dereferences to the source `str`, so slicing
/// and `&str` helpers keep working unchanged.
pub(crate) struct SourceText<'a> {
    text: &'a str,
    /// The parser input, when the execution view rewrites a callee.
    pub(super) original: Option<&'a str>,
    /// Byte offsets of every `\n`, in ascending order.
    newline_offsets: Vec<usize>,
}

impl<'a> SourceText<'a> {
    /// The text the offsets index.
    pub(crate) fn text(&self) -> &'a str {
        self.text
    }

    pub(crate) fn new(text: &'a str) -> Self {
        let newline_offsets = text
            .bytes()
            .enumerate()
            .filter_map(|(idx, byte)| (byte == b'\n').then_some(idx))
            .collect();
        Self {
            text,
            original: None,
            newline_offsets,
        }
    }

    /// A projected body has the same byte length as the parser input.
    pub(super) fn with_original(mut self, original: &'a str) -> Self {
        if !std::ptr::eq(self.text, original) {
            self.original = Some(original);
        }
        self
    }

    /// 1-indexed line for a 0-indexed byte offset (an oxc `u32` span bound
    /// widened to `usize`).
    ///
    /// The line is one plus the number of `\n` bytes strictly before
    /// `offset`. A `\r` is not a line break, so CRLF counts once and a lone
    /// `\r` never starts a line. An offset past the end of the text reports
    /// the last line, and an offset inside a multibyte character counts only
    /// the newlines before it. `\n` is a single-byte UTF-8 character that
    /// never appears inside a multibyte sequence, so counting `\n` bytes
    /// equals counting `\n` characters.
    pub(crate) fn line_for_offset(&self, offset: usize) -> usize {
        1 + self
            .newline_offsets
            .partition_point(|&newline| newline < offset)
    }
}

impl std::ops::Deref for SourceText<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.text
    }
}

/// The pre-index per-call scan: 1-indexed line for a 0-indexed byte offset,
/// counting newlines from byte 0. Kept only as the test oracle that
/// [`SourceText::line_for_offset`] must match exactly.
#[cfg(test)]
pub(crate) fn line_for_offset(source: &str, offset: usize) -> usize {
    let mut line: usize = 1;
    for (idx, ch) in source.char_indices() {
        if idx >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
        }
    }
    line
}

/// Whether an import specifier is relative: `./x`, `../x`, or the bare
/// current / parent directory `.` / `..` (`require('..')`, #4546). The one
/// predicate every resolver and disclosure uses, so `.` / `..` cannot be
/// relative to one site and a bare package or alias to another.
pub(crate) fn is_relative_specifier(specifier: &str) -> bool {
    specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../")
}

pub(crate) fn normalized_path(path: &Path) -> String {
    let mut normalized = path.to_string_lossy().replace('\\', "/");
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_string();
    }
    normalized
}

/// Allocation-free `normalized_path(path) == normalized` comparison for the
/// common case: a path already spelled with `/` separators needs no `replace`
/// allocation (`to_string_lossy` borrows for valid UTF-8), and the `./` prefix
/// strip borrows too. Only a backslash-spelled path pays the full
/// normalization, so the #10024 normalized-spelling collision semantics are
/// unchanged. The changed-line classifier compares every workspace owner
/// against each changed file, so the allocating form cost O(workspace owners
/// x changed files) throwaway Strings per check even for a one-line diff.
pub(crate) fn normalized_path_eq(path: &Path, normalized: &str) -> bool {
    let lossy = path.to_string_lossy();
    if !lossy.contains('\\') {
        let mut candidate = lossy.as_ref();
        while let Some(stripped) = candidate.strip_prefix("./") {
            candidate = stripped;
        }
        candidate == normalized
    } else {
        normalized_path(path) == normalized
    }
}

pub(crate) fn output_language_for(path: &Path) -> DomainLanguageId {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("js" | "jsx" | "mjs" | "cjs") => DomainLanguageId::JavaScript,
        _ => DomainLanguageId::TypeScript,
    }
}

/// Source extensions a JavaScript output spelling can stand for.
pub(crate) fn typescript_rewrite_targets(ext: &str) -> &'static [&'static str] {
    match ext {
        "js" => &["ts", "tsx"],
        "jsx" => &["tsx"],
        "mjs" => &["mts"],
        "cjs" => &["cts"],
        _ => &[],
    }
}

pub(crate) fn relative_import_base(test_file: &Path, source: &str) -> Option<PathBuf> {
    // Lexically normalize the joined path so `..` segments collapse before
    // probing; the test file and specifier are workspace-relative strings.
    // PathBuf accepts forward slashes in components on every platform.
    let test_dir = test_file.parent().unwrap_or(Path::new(""));
    let joined = test_dir.join(source);
    let mut base = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::ParentDir if base.pop() => {}
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => base.push(part),
            _ => return None,
        }
    }
    Some(base)
}

#[cfg(test)]
mod tests;
