use rustpython_parser::text_size::TextRange;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// A Python source text with a line-start index built once per file.
///
/// Fact extraction asks for the line of many AST ranges in the same file.
/// Counting newlines from byte 0 on every lookup made extraction
/// O(nodes x file length) (#4495); this index answers each lookup by binary
/// search instead. It dereferences to the source `str`, so text slicing and
/// `&str` helpers keep working unchanged.
pub(super) struct SourceText<'a> {
    text: &'a str,
    /// Byte offsets of every `\n`, in ascending order.
    newline_offsets: Rc<[usize]>,
    /// `typer.Typer()` receiver names, scanned once on first use; every
    /// owner in the file asks for them.
    cli_receiver_names: std::cell::OnceCell<Vec<String>>,
    /// Which of the file's `self.assert*` receivers are visibly stock
    /// `unittest.TestCase` ones, per class, scanned once on first use.
    standard_unittest_receivers:
        std::cell::OnceCell<super::oracles::stock_receivers::StockUnittestReceivers>,
    trusted_exception_names: std::cell::OnceCell<std::collections::BTreeSet<String>>,
    /// The file's `contextlib.suppress` bindings, scanned once on first use.
    suppress_bindings: std::cell::OnceCell<super::suppress_binding::SuppressBindings>,
    /// The names this file binds to `unittest.mock.ANY`, scanned once on
    /// first use (#17967).
    wildcard_bindings: std::cell::OnceCell<WildcardBindings>,
    /// The names an expected value may use, scanned once on first use
    /// (#20586).
    expected_value_names: std::cell::OnceCell<super::oracles::follows_error::ExpectedValueNames>,
}

/// The spellings that reach `unittest.mock.ANY` in one test file: bare names
/// bound by `from unittest.mock import ANY [as X]`, and receivers bound to
/// the mock module itself (`mock`, `unittest.mock`, an import alias). It also
/// names hand-written matcher classes shown permissive in the same file and
/// module names bound to an instance of one (#17967).
#[derive(Default)]
pub(super) struct WildcardBindings {
    pub(super) names: Vec<String>,
    pub(super) receivers: Vec<String>,
    /// Names bound by an import inside one function, with that function's
    /// range: the spelling counts only for expressions inside it (#17967).
    pub(super) scoped_names: Vec<(String, TextRange)>,
    /// Receivers bound to the mock module inside one function, scoped the
    /// same way as `scoped_names`.
    pub(super) scoped_receivers: Vec<(String, TextRange)>,
    pub(super) matcher_classes: Vec<String>,
    pub(super) matcher_names: Vec<String>,
}

/// Shortest text whose line index is kept for the next reader. Reading a
/// shorter one again costs less than replacing a kept index.
const SHARED_INDEX_BYTES: usize = 4 * 1024;

/// Longest text whose line index is kept, so a thread never holds more than
/// this and its index.
const SHARED_INDEX_MAX_BYTES: usize = 1024 * 1024;

thread_local! {
    /// The text last indexed on this thread and its line index. The readers
    /// of a changed line each index the whole file, one after the other
    /// (#20592).
    static LAST_INDEX: RefCell<Option<(String, Rc<[usize]>)>> = const { RefCell::new(None) };
}

/// Byte offsets of every `\n` of `text`, shared with the last reader when it
/// asked about the same text.
fn newline_offsets(text: &str) -> Rc<[usize]> {
    if !(SHARED_INDEX_BYTES..=SHARED_INDEX_MAX_BYTES).contains(&text.len()) {
        return scan_newlines(text);
    }
    let kept = LAST_INDEX.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(kept, _)| kept == text)
            .map(|(_, offsets)| Rc::clone(offsets))
    });
    if let Some(offsets) = kept {
        return offsets;
    }
    let offsets = scan_newlines(text);
    LAST_INDEX.with(|last| {
        *last.borrow_mut() = Some((text.to_string(), Rc::clone(&offsets)));
    });
    offsets
}

fn scan_newlines(text: &str) -> Rc<[usize]> {
    #[cfg(test)]
    INDEXED_BYTES.with(|bytes| bytes.set(bytes.get() + text.len()));
    text.bytes()
        .enumerate()
        .filter_map(|(idx, byte)| (byte == b'\n').then_some(idx))
        .collect()
}

#[cfg(test)]
thread_local! {
    static INDEXED_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Text bytes read for line indexes on this thread.
#[cfg(test)]
pub(super) fn indexed_bytes() -> usize {
    INDEXED_BYTES.with(std::cell::Cell::get)
}

impl<'a> SourceText<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            newline_offsets: newline_offsets(text),
            cli_receiver_names: std::cell::OnceCell::new(),
            standard_unittest_receivers: std::cell::OnceCell::new(),
            trusted_exception_names: std::cell::OnceCell::new(),
            suppress_bindings: std::cell::OnceCell::new(),
            wildcard_bindings: std::cell::OnceCell::new(),
            expected_value_names: std::cell::OnceCell::new(),
        }
    }

    /// 1-indexed line for a 0-indexed byte offset.
    ///
    /// The line is one plus the number of `\n` bytes strictly before
    /// `offset`. A `\r` is not a line break, so CRLF counts once. An offset
    /// past the end of the text reports the last line, and an offset inside
    /// a multibyte character counts only newlines before it. `\n` is a
    /// single-byte UTF-8 character that never appears inside a multibyte
    /// sequence, so counting `\n` bytes equals counting `\n` characters.
    pub(super) fn line_for_offset(&self, offset: usize) -> usize {
        1 + self
            .newline_offsets
            .partition_point(|&newline| newline < offset)
    }

    /// The text of `range`.
    pub(super) fn slice(&self, range: TextRange) -> String {
        text_for_range(self.text, range)
    }

    /// The file's `NAME = typer.Typer(...)` receivers, computed by `scan` on
    /// the first call and reused after.
    pub(super) fn cli_receiver_names(&self, scan: impl FnOnce(&str) -> Vec<String>) -> &[String] {
        self.cli_receiver_names.get_or_init(|| scan(self.text))
    }
}

impl SourceText<'_> {
    /// The bounded builtin exception names whose bindings this file preserves.
    /// Computed only if a handler needs them, then reused across all tests.
    pub(super) fn trusted_exception_names(
        &self,
        scan: impl FnOnce(&str) -> std::collections::BTreeSet<String>,
    ) -> &std::collections::BTreeSet<String> {
        self.trusted_exception_names.get_or_init(|| scan(self.text))
    }

    /// Which spellings call `contextlib.suppress` in this file (#17971).
    pub(super) fn suppress_bindings(&self) -> &super::suppress_binding::SuppressBindings {
        self.suppress_bindings
            .get_or_init(|| super::suppress_binding::SuppressBindings::scan(self.text))
    }

    /// The file's bindings of `unittest.mock.ANY`, computed by `scan` on the
    /// first call and reused after.
    pub(super) fn wildcard_bindings(
        &self,
        scan: impl FnOnce(&str) -> WildcardBindings,
    ) -> &WildcardBindings {
        self.wildcard_bindings.get_or_init(|| scan(self.text))
    }

    /// Computed by `scan` on the first call and reused after.
    pub(super) fn expected_value_names(
        &self,
        scan: impl FnOnce(&str) -> super::oracles::follows_error::ExpectedValueNames,
    ) -> &super::oracles::follows_error::ExpectedValueNames {
        self.expected_value_names.get_or_init(|| scan(self.text))
    }

    /// Computed by `scan` on the first call and reused after.
    pub(super) fn standard_unittest_receivers(
        &self,
        scan: impl FnOnce(&str) -> super::oracles::stock_receivers::StockUnittestReceivers,
    ) -> &super::oracles::stock_receivers::StockUnittestReceivers {
        self.standard_unittest_receivers
            .get_or_init(|| scan(self.text))
    }
}

impl std::ops::Deref for SourceText<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.text
    }
}

pub(super) fn line_for_range_start(source: &SourceText<'_>, range: TextRange) -> usize {
    source.line_for_offset(usize::from(range.start()))
}

pub(super) fn line_for_range_end(source: &SourceText<'_>, range: TextRange) -> usize {
    source.line_for_offset(usize::from(range.end()))
}

pub(super) fn text_for_range(source: &str, range: TextRange) -> String {
    let start = usize::from(range.start()).min(source.len());
    let end = usize::from(range.end()).min(source.len());
    source.get(start..end).unwrap_or_default().to_string()
}

/// The byte offset just past the `:` that ends a `def` signature starting at
/// `def_offset`: the first colon outside strings, comments and brackets. A
/// quote does not run past its line. `None` when no such colon is found.
pub(super) fn signature_colon_end(text: &str, def_offset: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut comment = false;
    for (index, ch) in text.get(def_offset..)?.char_indices() {
        if ch == '\n' {
            quote = None;
            escaped = false;
            comment = false;
            continue;
        }
        if comment {
            continue;
        }
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '#' => comment = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => return Some(def_offset + index + 1),
            _ => {}
        }
    }
    None
}

pub(super) fn normalized_path(path: &Path) -> String {
    let mut normalized = path.to_string_lossy().replace('\\', "/");
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_string();
    }
    normalized
}

pub(in crate::analysis::language) fn is_test_file(path: &Path) -> bool {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if file_name.starts_with("test_")
        || file_name.ends_with("_test.py")
        || file_name == "tests.py"
        || file_name == "test.py"
    {
        return true;
    }
    path.components().any(|component| {
        let text = component.as_os_str().to_string_lossy();
        text == "tests" || text == "test"
    })
}

/// The test's own `def`, parsed from its body text.
pub(super) fn test_body(test: &super::PythonTest) -> Option<Vec<rustpython_parser::ast::Stmt>> {
    use rustpython_parser::ast::{Mod, Stmt};
    let Mod::Module(module) =
        super::source_facts::parse_module_result(&test.file, &test.body_text).ok()?
    else {
        return None;
    };
    // The test's own `def`, by name: the body text is its source span.
    let name = test.name.rsplit('.').next()?;
    module
        .body
        .into_iter()
        .find_map(|statement| match statement {
            Stmt::FunctionDef(function) if function.name.as_str() == name => Some(function.body),
            _ => None,
        })
}
