use super::admission::PythonAdmissionContext;
use super::module_constants::{
    module_constants_with_arithmetic, module_object_bindings, with_module_rebinding,
};
use super::owners_tests::{
    TestImportContext, collect_exported_mixin_tests, collect_imports_from_statements,
    collect_owners_from_statements, collect_tests_from_statements, imported_mixin_uses,
    module_owner,
};
use super::source_utils::{
    SourceText, is_test_file, line_for_range_end, line_for_range_start, text_for_range,
};
use super::{PythonFramework, PythonOwner, PythonTest, expr_full_name};
use crate::domain::{LanguageId as DomainLanguageId, OwnerKind, StaticLimitKind};
use rustpython_parser::{
    ast::{self, Expr, Mod, Ranged, Stmt},
    text_size::{TextRange, TextSize},
};
use std::{
    io::Read,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonSourceFacts {
    pub(super) file: PathBuf,
    #[serde(skip, default = "super::fact_serde::python_language")]
    pub(super) language: &'static str,
    pub(super) owners: Vec<PythonOwner>,
    pub(super) tests: Vec<PythonTest>,
    /// Module-level `@pytest.fixture` functions (#4563).
    pub(super) fixtures: Vec<super::PythonFixtureDef>,
    /// Fixture-reaching code `fixtures` does not record (#9619).
    pub(super) fixture_side_effects: super::fixtures::FixtureSideEffects,
    /// Fixtures, hooks and marks that may replace the owner around a test.
    pub(super) substitution_scope: super::fixture_substitution::SubstitutionScope,
    /// Single-assert helper defs of the module (#9419).
    pub(super) helper_module: super::helper_assertions::PythonHelperModule,
    /// The file is a `conftest.py` that installs implicit setup around the
    /// tests in its scope (#6657). A conftest that failed to parse is not
    /// flagged here; the workspace pass treats any limitation as unreadable.
    pub(super) conftest_implicit_setup: bool,
    /// The file is a `conftest.py` declaring any fixture or `pytest_*` hook
    /// (or installing implicit setup): a test below it may reach project code
    /// through it (#5491 `missing_input` fails closed on its existence).
    pub(super) conftest_declares_fixture_or_hook: bool,
    pub(super) facts: Vec<PythonSourceFact>,
    pub(super) limitations: Vec<PythonSourceLimitation>,
    pub(super) docstring_line_ranges: Vec<RangeInclusive<usize>>,
    /// Physical lines of every `import` / `from ... import` statement, at any
    /// nesting depth (a multi-line parenthesized import spans several lines).
    pub(super) import_line_ranges: Vec<RangeInclusive<usize>>,
    /// Attribute names the file's statements assign, from this parse of the
    /// original source; None when it does not parse. The workspace foreign
    /// index reads it instead of parsing every file again (#10914).
    pub(super) assigned_attributes: Option<Vec<String>>,
    /// Writes of `<module>.<attr>` in this file (`mod.NAME = ...`,
    /// `setattr(mod, "NAME", ...)`, `monkeypatch.setattr(...)`) so the
    /// workspace pass can refuse a test-module constant another file
    /// rebinds (#11424).
    #[serde(default)]
    pub(super) module_attribute_writes: Vec<super::module_constants::PythonModuleAttributeWrite>,
    /// The foreign index's lexes of the source as written; filled only by
    /// [`extract_workspace_source_facts`], so the workspace index reads them
    /// instead of lexing every file again (#10914).
    pub(super) foreign_lexes: Option<super::module_value::ForeignLexes>,
    /// The file's star-export answers for its public owners, from the
    /// source-fact parse; set only by [`extract_workspace_source_facts`] on a
    /// non-test file that parses, the files whose owners the workspace keeps
    /// (#10914).
    pub(super) star_facts: Option<super::reexports::PrimedStarFacts>,
    /// The bindings the derived-expectation pass reads, from this parse of
    /// the file as written; set only by [`extract_workspace_source_facts`] on
    /// a test file that parses, so a warm run does not parse every test file
    /// again for them.
    #[serde(default)]
    pub(super) derived_bindings: Option<super::derived_expectation::FileBindings>,
    /// A test file's uncollected top-level classes' `test*` members, read as
    /// tests of that class for a consumer in a sibling module
    /// (`imported_mixins.rs`, #17852). Never tests of this file on their own.
    #[serde(default)]
    pub(super) exported_mixin_tests: Vec<PythonTest>,
    /// The classes of `exported_mixin_tests` that override what the runner
    /// calls (`mixin_run_hooks.rs`).
    #[serde(default)]
    pub(super) overriding_mixins: Vec<String>,
    /// A test file's `TestCase` classes whose first opaque base a `from`
    /// import binds (`imported_mixins.rs`, #17852).
    #[serde(default)]
    pub(super) imported_mixin_uses: Vec<super::imported_mixins::PythonImportedMixinUse>,
    /// A test file's classes that only an imported base can make a unittest
    /// case, with their tests (`project_case_bases.rs`, #21496).
    #[serde(default)]
    pub(super) imported_base_tests: super::project_case_bases::ImportedBaseTests,
    /// What this non-test module's own level proves about route
    /// applications: factories and router inclusions (`route_apps.rs`,
    /// #14144/#14145). Default for a test file or one that does not parse.
    #[serde(default)]
    pub(super) route_apps: super::route_apps::RouteAppFacts,
    /// Module-level `Name = Machine.TestCase` registrations of Hypothesis
    /// state machines in a test file (#10761).
    #[serde(default)]
    pub(super) generated_machines: Vec<super::generated_machine::PythonGeneratedMachine>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonSourceFact {
    pub(super) kind: PythonSourceFactKind,
    pub(super) file: PathBuf,
    pub(super) owner: Option<String>,
    pub(super) start_line: usize,
    pub(super) end_line: usize,
    pub(super) start_byte: usize,
    pub(super) end_byte: usize,
    pub(super) text: String,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(super) enum PythonSourceFactKind {
    Module,
    Class,
    Function,
    Method,
    Decorator,
    Parameter,
    Return,
    Raise,
    Predicate,
    Comparison,
    BooleanExpression,
    Call,
    Assignment,
    AttributeWrite,
    DictLiteral,
    ListLiteral,
    SetLiteral,
    StringLiteral,
    PrintCall,
    LogCall,
}

impl PythonSourceFactKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Class => "class",
            Self::Function => "function",
            Self::Method => "method",
            Self::Decorator => "decorator",
            Self::Parameter => "parameter",
            Self::Return => "return",
            Self::Raise => "raise",
            Self::Predicate => "predicate",
            Self::Comparison => "comparison",
            Self::BooleanExpression => "boolean_expression",
            Self::Call => "call",
            Self::Assignment => "assignment",
            Self::AttributeWrite => "attribute_write",
            Self::DictLiteral => "dict_literal",
            Self::ListLiteral => "list_literal",
            Self::SetLiteral => "set_literal",
            Self::StringLiteral => "string_literal",
            Self::PrintCall => "print_call",
            Self::LogCall => "log_call",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonSourceLimitation {
    pub(super) kind: StaticLimitKind,
    pub(super) evidence: String,
    pub(super) missing: String,
}

/// Detect Python test frameworks for a workspace root (#2106 / #7664).
///
/// Marker set the adapter's code-level detection implies:
///
/// - pytest: `pytest.ini`, `conftest.py`, or a pytest section in
///   `pyproject.toml` / `setup.cfg` / `tox.ini` (a bare pyproject.toml is
///   PEP 517 packaging, not pytest evidence — #2183 review);
///   when those markers are absent, bounded code evidence of
///   `import pytest` / `from pytest import ...` in a Python test file at
///   the root or in `tests/` / `test/` also counts (#7662);
/// - unittest: no config exists by design, so detection uses bounded code
///   evidence (`import unittest` in a Python test file at the root or in
///   `tests/` / `test/`), matching what the adapter detects from source.
///
/// Test-path admission reuses the shared [`is_test_file`] predicate (#7706):
/// Django-conventional `tests.py` / `test.py` modules and `*_test.py`
/// siblings enter the scan on the same terms the adapter's test index uses
/// (#7385), and discovery descends one level into immediate app directories
/// (the `django-admin startapp` layout keeps unittest tests in
/// `<app>/tests.py`). Every scan stays bounded: 64 admitted `.py` test
/// candidates per directory, sorted by file name before the cap so the
/// bounded answer is deterministic, and a 4096-byte prefix read per file.
///
/// Config-file pytest markers add pytest; they do not skip the unittest
/// scan, so a mixed repo reports both frameworks (#7664). Pytest is listed
/// first when both are present so primary-of-set consumers stay pytest-first.
/// Fail-closed: empty when no marker matches — callers must report
/// "not detected", never guess.
pub(crate) fn detect_python_test_frameworks(root: &Path) -> Vec<PythonFramework> {
    let mut saw_pytest = root.join("pytest.ini").exists()
        || root.join("conftest.py").exists()
        // A bare pyproject.toml is PEP 517 packaging, not pytest evidence
        // (#2183 review); only an actual pytest section counts.
        || ini_section_present(&root.join("pyproject.toml"), "[tool.pytest.ini_options]")
        || ini_section_present(&root.join("setup.cfg"), "[tool:pytest]")
        || ini_section_present(&root.join("tox.ini"), "[pytest]");
    let mut saw_unittest = false;
    'dirs: for dir in python_framework_scan_dirs(root) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        // #8706: sort by file name and count only admitted `.py` test file
        // candidates toward the per-directory cap. The #8257 review applied
        // the same discipline to the app-directory list; capping the raw
        // entry stream here let 64 non-test entries starve the scan of every
        // test file and made the surviving set depend on unspecified
        // `read_dir` enumeration order, so the same repository could report
        // a different framework set between runs and machines. The
        // `is_file` gate extends the same discipline to test-named
        // directories: a directory named `test_*.py` cannot be read for
        // evidence, so admitting it toward the cap would starve real test
        // files behind it (review of #8706, PR #8901). The cheap name filter
        // runs before the `is_file` stat so a huge directory costs one stat
        // per test-looking name, not per entry (PR #8901 review, graphite
        // finding); sorting after the filters keeps the capped answer
        // deterministic without ordering every unrelated entry.
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(".py") && is_test_file(path))
            })
            .filter(|path| {
                // Only regular files count toward the cap (RIPR-SPEC-0285):
                // `is_file` follows symlinks, and a symlinked `.py` entry
                // would consume one of the 64 candidate slots before the
                // evidence read rejects it, starving a real test file
                // (PR #8901 review, coderabbit). `symlink_metadata` never
                // follows the final component.
                std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
            })
            .collect();
        candidates.sort();
        for path in candidates.iter().take(PYTHON_FRAMEWORK_SCAN_DIR_ENTRY_CAP) {
            // Bounded evidence read: the import line is at the top of the
            // file, so a small prefix suffices. Read at most that prefix so a
            // large test file cannot exhaust memory when config markers keep
            // the unittest scan running (#7664 review).
            let Some(text) = read_framework_evidence_prefix(path) else {
                continue;
            };
            // #8707: docstrings and usage-example strings that merely SHOW an
            // import are not framework evidence; only code lines count.
            let code = code_lines_outside_triple_quoted_strings(&text);
            if !saw_pytest && code.lines().any(is_pytest_import_line) {
                saw_pytest = true;
            }
            if !saw_unittest && text_has_unittest_framework_import(&code) {
                saw_unittest = true;
            }
            if saw_pytest && saw_unittest {
                break 'dirs;
            }
        }
    }
    let mut frameworks = Vec::new();
    if saw_pytest {
        frameworks.push(PythonFramework::Pytest);
    }
    if saw_unittest {
        frameworks.push(PythonFramework::Unittest);
    }
    frameworks
}

/// Directories scanned for Python framework import evidence: the workspace
/// root, its `tests`/`test` directories, and each immediate app directory
/// one level down (the Django `startapp` layout keeps tests in
/// `<app>/tests.py` — #7706). `tests`/`test` stay listed even when they do
/// not exist; a missing directory simply skips. App directories are sorted
/// so the bounded scan order is deterministic across filesystems, and
/// capped so a repo with hundreds of packages cannot expand the read.
fn python_framework_scan_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf(), root.join("tests"), root.join("test")];
    // Review (#8257): collect every immediate directory first, then sort,
    // then cap. Capping the raw entry stream before filtering let 64
    // non-directory entries starve the scan and made the surviving set
    // depend on arbitrary filesystem order.
    let mut app_dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .filter(|path| {
                    !matches!(
                        path.file_name().and_then(|name| name.to_str()),
                        Some("tests") | Some("test")
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    app_dirs.sort();
    app_dirs.truncate(64);
    dirs.extend(app_dirs);
    dirs
}

/// Primary detected Python test framework: the first entry of
/// [`detect_python_test_frameworks`] (pytest before unittest). Adapter
/// repo-input still stores a single `Option`; doctor prints the full set.
pub(crate) fn detect_python_test_framework(root: &Path) -> Option<PythonFramework> {
    detect_python_test_frameworks(root).into_iter().next()
}

/// Bytes inspected for framework import evidence. The read consumes at most
/// one extra byte so a cut final line can be dropped instead of classified.
const PYTHON_FRAMEWORK_EVIDENCE_PREFIX_BYTES: u64 = 4096;

/// Admitted `.py` test file candidates inspected per scanned directory. The
/// cap counts candidates after the file / `.py` / test-path admission
/// filters, never raw directory entries, so non-test files and test-named
/// directories cannot starve the scan (#8706, PR #8901 review).
const PYTHON_FRAMEWORK_SCAN_DIR_ENTRY_CAP: usize = 64;

/// Lines of `text` that are code — every line that does not fall inside a
/// triple-quoted string literal. Docstrings and usage-example strings that
/// merely SHOW an `import unittest` / `import pytest` line are not framework
/// evidence (#8707); a `tests.py` / `test.py` module is admitted by file name
/// alone (#7706), so string awareness is what keeps a helper module's
/// example text from reporting a confirmed framework. The scanner tracks
/// the dominant triple-quote state: it stops scanning a line at an
/// unquoted `#` and skips ordinary single-line string contents before
/// looking for triple-quote delimiters, so a comment like
/// `# use """ for docstrings` or a literal like `x = "'''"` cannot open a
/// phantom string that swallows later real imports (review of #8707,
/// PR #8901). This remains a bounded heuristic, not a full tokenization:
/// single-line strings cannot place an import at line start, and the
/// import matchers already reject lookalike tokens.
fn code_lines_outside_triple_quoted_strings(text: &str) -> String {
    let mut out = String::new();
    let mut open: Option<char> = None;
    for line in text.lines() {
        if open.is_none() {
            out.push_str(line);
        }
        out.push('\n');
        update_triple_quote_state(line, &mut open);
    }
    out
}

/// Advance the triple-quote state across one line. Outside a string, an
/// unquoted `#` ends the scannable line and an ordinary single-line string
/// is skipped to its matching unescaped quote, so delimiters inside
/// comments and string literals never toggle the state (review of #8707,
/// PR #8901). Inside a triple-quoted string only the matching closing
/// delimiter matters; `#` and quotes of the other delimiter are content.
fn update_triple_quote_state(line: &str, open: &mut Option<char>) {
    let mut rest = line;
    loop {
        if let Some(delimiter) = *open {
            match find_closing_triple(rest, delimiter) {
                Some(end) => {
                    *open = None;
                    rest = &rest[end..];
                }
                None => return,
            }
            continue;
        }
        match find_triple_open(rest) {
            Some((delimiter, after)) => {
                *open = Some(delimiter);
                rest = &rest[after..];
            }
            None => return,
        }
    }
}

/// End (exclusive) of the first unescaped closing triple delimiter in
/// `text`, or `None` when the string continues past this line.
fn find_closing_triple(text: &str, delimiter: char) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = delimiter as u8;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            // A backslash escapes the next character.
            index += 2;
            continue;
        }
        if bytes[index] == quote && bytes[index..].starts_with(&[quote, quote, quote]) {
            return Some(index + 3);
        }
        index += 1;
    }
    None
}

/// Scan code outside any string for the first triple-quote delimiter.
/// Returns the delimiter and the index just past the opening triple quote
/// when one starts on this line. An unquoted `#` ends the scan (the rest is
/// a comment) and an ordinary single-line string is skipped to its
/// matching unescaped closing quote, so neither can contribute a phantom
/// delimiter.
fn find_triple_open(code: &str) -> Option<(char, usize)> {
    let bytes = code.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            // The rest of the line is a comment.
            b'#' => return None,
            quote @ (b'"' | b'\'') => {
                if bytes[index..].starts_with(&[quote, quote, quote]) {
                    return Some((quote as char, index + 3));
                }
                // Ordinary single-line string: skip to its matching
                // unescaped closing quote on the same line.
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                    } else if bytes[index] == quote {
                        index += 1;
                        break;
                    } else {
                        index += 1;
                    }
                }
            }
            _ => index += 1,
        }
    }
    None
}

fn read_framework_evidence_prefix(path: &Path) -> Option<String> {
    let file = crate::bounded_input::open_repository_file(path).ok()?;
    let mut buf = Vec::new();
    file.take(PYTHON_FRAMEWORK_EVIDENCE_PREFIX_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    drop_truncated_final_line(&mut buf, PYTHON_FRAMEWORK_EVIDENCE_PREFIX_BYTES as usize);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// When the file continues past `prefix_bytes`, the last inspected line may
/// be a cut identifier (`import unittest` vs `import unittest_extra`). Keep
/// that line only when it is newline-terminated, including the case where
/// the newline sits in the extra lookahead byte.
fn drop_truncated_final_line(buf: &mut Vec<u8>, prefix_bytes: usize) {
    let Some(&extra) = buf.get(prefix_bytes) else {
        return;
    };
    buf.truncate(prefix_bytes);
    if buf.last() == Some(&b'\n') || extra == b'\n' {
        return;
    }
    match buf.iter().rposition(|&b| b == b'\n') {
        Some(idx) => buf.truncate(idx + 1),
        None => buf.clear(),
    }
}

/// Whether a line is a real pytest import statement — `import pytest`,
/// `import pytest as ...`, or `from pytest import ...` — at a token
/// boundary. Comment lines and lookalike identifiers (`import pytesting`)
/// do not count (#7662).
fn is_pytest_import_line(line: &str) -> bool {
    is_top_level_module_import_line(line, "pytest")
}

/// Whether prefix text contains unittest-framework import evidence.
/// Parenthesized `from unittest import (...)` and explicit-backslash
/// continuations are accumulated across lines before mock-only
/// classification (#7664 review).
fn text_has_unittest_framework_import(text: &str) -> bool {
    let mut pending = String::new();
    let mut pending_backslash = false;
    for line in text.lines() {
        let trimmed = strip_python_line_comment(line);
        if trimmed.is_empty() {
            continue;
        }
        if pending.is_empty() {
            if unittest_from_import_is_open_paren(trimmed) {
                pending.push_str(trimmed);
                continue;
            }
            if unittest_from_import_is_backslash_continuation(trimmed) {
                pending.push_str(without_trailing_backslash(trimmed));
                pending_backslash = true;
                continue;
            }
            if is_unittest_import_line(trimmed) {
                return true;
            }
        } else {
            pending.push(' ');
            let continues = trimmed.ends_with('\\');
            pending.push_str(without_trailing_backslash(trimmed));
            let finished = if pending_backslash {
                !continues
            } else {
                pending.contains(')')
            };
            if finished {
                pending_backslash = false;
                let complete = std::mem::take(&mut pending);
                if is_unittest_import_line(&complete) {
                    return true;
                }
            }
        }
    }
    false
}

fn strip_python_line_comment(line: &str) -> &str {
    match line.split_once('#') {
        Some((code, _)) => code.trim(),
        None => line.trim(),
    }
}

fn unittest_from_import_is_open_paren(trimmed: &str) -> bool {
    let Some(imported) = unittest_from_import_names(trimmed) else {
        return false;
    };
    imported.contains('(') && !imported.contains(')')
}

fn unittest_from_import_is_backslash_continuation(trimmed: &str) -> bool {
    unittest_from_import_names(trimmed).is_some() && trimmed.ends_with('\\')
}

fn without_trailing_backslash(trimmed: &str) -> &str {
    match trimmed.strip_suffix('\\') {
        Some(rest) => rest.trim_end(),
        None => trimmed,
    }
}

/// Whether a line is a real unittest import statement — `import unittest`,
/// `import unittest as ...`, or `from unittest import ...` — at a token
/// boundary. Comment lines and lookalike identifiers (`import unittesting`)
/// do not count (#2106 review). `from unittest import mock` is the mock
/// library, not unittest-framework evidence (#7664 review).
fn is_unittest_import_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with('#') {
        return false;
    }
    if let Some(imported) = unittest_from_import_names(trimmed) {
        return !unittest_from_import_is_mock_only(imported);
    }
    is_top_level_module_import_line(line, "unittest")
}

fn unittest_from_import_names(trimmed: &str) -> Option<&str> {
    let rest = trimmed.strip_prefix("from ")?;
    let after_module = rest.strip_prefix("unittest")?;
    after_module.strip_prefix(" import")
}

/// `from unittest import mock` / `from unittest import mock as umock` is not
/// a test runner. A mixed pytest repo that only mocks through unittest must
/// not grow a `python: unittest` doctor surface. Parentheses are stripped so
/// `from unittest import (mock)` stays mock-only.
fn unittest_from_import_is_mock_only(imported: &str) -> bool {
    let imported = imported.replace(['(', ')'], " ");
    let mut saw_name = false;
    for name in imported
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        saw_name = true;
        let Some(ident) = name.split_whitespace().next() else {
            return false;
        };
        if ident != "mock" {
            return false;
        }
    }
    saw_name
}

/// Token-boundary `import <module>` / `from <module> import ...` matcher.
/// A following space after the module name admits aliases such as
/// `import pytest as pt`; a glued lookalike (`import pytesting`) does not.
fn is_top_level_module_import_line(line: &str, module: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with('#') {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("from ") {
        return rest
            .strip_prefix(module)
            .is_some_and(|rest| rest.starts_with(" import"));
    }
    trimmed.strip_prefix("import ").is_some_and(|rest| {
        rest.strip_prefix(module)
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(' '))
    })
}

/// Whether an INI-style file exists and contains the given section header.
fn ini_section_present(path: &Path, section: &str) -> bool {
    crate::bounded_input::read_repository_artifact(path)
        .map(|text| text.lines().any(|line| line.trim() == section))
        .unwrap_or(false)
}

/// Parse `source` as a Python module, memoized per thread (#17677).
///
/// Returns an owned copy of the shared tree; callers that only read the tree
/// can borrow it through [`super::module_parse::parse_module_shared`] instead.
pub(super) fn parse_module_result(path: &Path, source: &str) -> Result<Mod, String> {
    super::module_parse::parse_module_shared(path, source).map(|module| (*module).clone())
}

#[cfg(test)]
pub(super) fn parse_module(path: &Path, source: &str) -> Option<Mod> {
    parse_module_result(path, source).ok()
}

/// The producer-owned parse-error row of a failed snapshot, if any.
///
/// `extract_source_facts` types a failed module parse as an
/// `UnsupportedSyntax` limitation whose evidence carries the
/// `source_fact_parse_error` prefix; this keeps the failure-shape knowledge
/// inside the producer that owns it. The repo-mode evidence producer
/// (#3554 PR B) uses this to emit a typed `ParseFailure` limitation and drop
/// the file from the analyzed denominator.
pub(super) fn source_facts_parse_error(
    facts: &PythonSourceFacts,
) -> Option<&PythonSourceLimitation> {
    facts.limitations.iter().find(|limitation| {
        limitation.kind == StaticLimitKind::UnsupportedSyntax
            && limitation.evidence.starts_with("source_fact_parse_error")
    })
}

/// The producer-owned *syntax* parse-error row: a failed module parse the
/// nesting budget did not cause. The PR-local diff/worktree pass (#6824)
/// promotes this into a run-level `producer_failure` limitation so an
/// unparseable changed file can never yield an analyzed, limitations-empty
/// zero. Budget refusals keep their own typed `parse_budget` promotion and
/// stay excluded here, so a budget-capped file never emits two limitations.
pub(super) fn source_facts_syntax_parse_error(
    facts: &PythonSourceFacts,
) -> Option<&PythonSourceLimitation> {
    facts.limitations.iter().find(|limitation| {
        limitation.kind == StaticLimitKind::UnsupportedSyntax
            && limitation.evidence.starts_with("source_fact_parse_error")
            && !limitation.evidence.contains("parse_budget:")
    })
}

/// [`extract_source_facts`] for a workspace file the foreign index will read:
/// also lexes the source as written for that index (#10914).
pub(super) fn extract_workspace_source_facts(file: &Path, source: &str) -> PythonSourceFacts {
    let mut facts = extract_source_facts_with(file, source, true, true);
    facts.foreign_lexes = super::module_value::ForeignLexes::for_workspace(source);
    facts
}

pub(super) fn extract_source_facts(file: &Path, source: &str) -> PythonSourceFacts {
    extract_source_facts_with(file, source, false, true)
}

/// `workspace` also answers the star-export questions of the file's public
/// owners from this parse, which the workspace re-export pass would otherwise
/// parse the file again for. `inline` reads a test's calls of its file's own
/// helpers as the helpers' statements; a source written that way is final.
fn extract_source_facts_with(
    file: &Path,
    source: &str,
    workspace: bool,
    inline: bool,
) -> PythonSourceFacts {
    let mut snapshot = PythonSourceFacts {
        file: file.to_path_buf(),
        language: DomainLanguageId::Python.as_str(),
        owners: Vec::new(),
        tests: Vec::new(),
        fixtures: Vec::new(),
        fixture_side_effects: super::fixtures::FixtureSideEffects::default(),
        substitution_scope: super::fixture_substitution::SubstitutionScope::unparsed(),
        helper_module: super::helper_assertions::PythonHelperModule::default(),
        conftest_implicit_setup: false,
        conftest_declares_fixture_or_hook: false,
        facts: Vec::new(),
        limitations: Vec::new(),
        docstring_line_ranges: Vec::new(),
        import_line_ranges: Vec::new(),
        assigned_attributes: None,
        foreign_lexes: None,
        star_facts: None,
        module_attribute_writes: Vec::new(),
        derived_bindings: None,
        exported_mixin_tests: Vec::new(),
        overriding_mixins: Vec::new(),
        imported_mixin_uses: Vec::new(),
        imported_base_tests: Default::default(),
        route_apps: super::route_apps::RouteAppFacts::default(),
        generated_machines: Vec::new(),
    };
    let module = match parse_module_result(file, source) {
        Ok(Mod::Module(mut module)) => {
            if is_test_file(file) {
                module.body =
                    super::guarded_imports::with_guarded_imports_open(source, module.body);
            }
            module
        }
        Ok(_) => {
            snapshot.limitations.push(PythonSourceLimitation {
                kind: StaticLimitKind::UnsupportedSyntax,
                evidence: "source_fact_parse_error: parse_error: expected Python module"
                    .to_string(),
                missing: "Static limit `unsupported_syntax`: malformed Python prevented source-fact extraction.".to_string(),
            });
            return snapshot;
        }
        Err(parse_reason) => {
            snapshot.limitations.push(PythonSourceLimitation {
                kind: StaticLimitKind::UnsupportedSyntax,
                evidence: format!("source_fact_parse_error: {parse_reason}"),
                missing: "Static limit `unsupported_syntax`: malformed Python prevented source-fact extraction.".to_string(),
            });
            return snapshot;
        }
    };
    snapshot.assigned_attributes = Some(super::module_constants::assigned_attribute_names(
        &module.body,
    ));
    let imports = collect_imports_from_statements(file, &module.body);
    let file_imports = super::shared_list::SharedList::from(imports.as_slice());
    snapshot.module_attribute_writes =
        super::module_constants::module_attribute_writes(file, &module.body, &imports);
    // A plain test's calls to a same-file assertion helper read as the
    // helper's asserts (#9636); extract from the rewritten source, which keeps
    // every line number. The foreign index reads the file as written, so the
    // assigned attributes stay those of the original source.
    if inline
        && is_test_file(file)
        && let Some(inlined) = super::helper_inline::inline_test_helpers(source, &module.body)
        // Defence in depth: a rewrite that fails to parse degrades to the
        // original source (unknown), never to a file with no tests.
        && let Ok(Mod::Module(inlined_module)) = parse_module_result(file, &inlined)
    {
        let mut rewritten = extract_source_facts_with(file, &inlined, false, false);
        // A class of another file that inherits these tests may define their
        // `self.` helper again.
        let mixins: std::collections::BTreeSet<String> = rewritten
            .exported_mixin_tests
            .iter()
            .filter_map(|test| test.qualified_name.split_once('.'))
            .map(|(class, _)| class.to_string())
            .collect();
        if !mixins.is_empty() {
            let kept = super::helper_inline::inline_outside(source, &module.body, &mixins);
            let kept = kept.as_deref().unwrap_or(source);
            if kept != inlined {
                rewritten.exported_mixin_tests =
                    extract_source_facts_with(file, kept, false, false).exported_mixin_tests;
            }
        }
        // Tests an imported base may add take the same passes as the others.
        let certain_tests = rewritten.tests.len();
        rewritten
            .tests
            .append(&mut rewritten.imported_base_tests.tests);
        // A test whose helper call was inlined no longer spells the helper;
        // read the file as written so it keeps the helper reach (#19567).
        for test in &mut rewritten.tests {
            test.constant_rebinding.helper_reach_inlined = !test.constant_rebinding.implicit_reach;
        }
        super::admission::mark_helper_reach(source, &module.body, &mut rewritten.tests);
        // The body of a helper read whole into its tests spells their calls again.
        let called = super::helper_inline::helpers_read_whole(
            (source, &module.body),
            (&inlined, &inlined_module.body),
        );
        if !called.is_empty() {
            let names_outside = |left_out: &std::collections::BTreeSet<String>| {
                super::constant_arithmetic::names_outside_tests_and(
                    &inlined,
                    &inlined_module.body,
                    left_out,
                )
                .map(std::sync::Arc::new)
            };
            // A function that nothing runs is left out as well (#22204), and
            // comes back when something outside the file may run it.
            let mut read = called.clone();
            read.extend(super::helper_inline::functions_nothing_runs(
                &inlined,
                &inlined_module.body,
            ));
            let called_names = names_outside(&called);
            let names = if read.len() == called.len() {
                called_names.clone()
            } else {
                names_outside(&read)
            };
            let others_called = super::admission::module_helpers_but(&inlined_module.body, &called);
            let others = super::admission::module_helpers_but(&inlined_module.body, &read);
            for test in &mut rewritten.tests {
                let bindings = &mut test.constant_rebinding;
                bindings.names_outside_called_helpers = called_names.clone();
                bindings.names_outside_read_helpers = names.clone();
                bindings.helper_reach_inlined |= !others_called;
                bindings.helper_reach_unrun_only = !bindings.helper_reach_inlined && !others;
                bindings.helper_reach_inlined |= !others;
            }
        }
        rewritten.assigned_attributes = snapshot.assigned_attributes;
        rewritten.module_attribute_writes = snapshot.module_attribute_writes;
        // The re-export pass reads the file as written.
        // Only a test file is inlined, and the workspace keeps a test file's
        // tests, not its owners: it needs the helper answers alone.
        if workspace {
            super::known_equality_helpers::prove_known_equality_helpers(
                source,
                Some(&module.body),
                &mut rewritten.tests,
            );
            super::known_equality_helpers::prove_known_equality_helpers(
                source,
                Some(&module.body),
                &mut rewritten.exported_mixin_tests,
            );
            // The names a helper's statements bind in a test are in the
            // rewritten source alone.
            rewritten.derived_bindings =
                Some(super::derived_expectation::FileBindings::read_inlined(
                    &inlined_module.body,
                    inlined,
                ));
        }
        rewritten.imported_base_tests.tests = rewritten.tests.split_off(certain_tests);
        return rewritten;
    }
    // One line-start index per file; every line lookup below is a binary
    // search against it rather than a rescan from byte 0 (#4495).
    let written = source;
    let source = &SourceText::new(source);

    let module_range = TextRange::new(
        TextSize::from(0),
        TextSize::from(u32::try_from(source.len()).unwrap_or(u32::MAX)),
    );
    push_source_fact(
        &mut snapshot.facts,
        file,
        source,
        PythonSourceFactKind::Module,
        None,
        module_range,
    );

    let module_constants = module_constants_with_arithmetic(source, &module.body);
    collect_owners_from_statements(
        file,
        source,
        &module.body,
        None,
        None,
        &file_imports,
        &module_constants,
        &mut snapshot.owners,
    );
    super::module_namesake::mark_module_namesakes(file, &module.body, &mut snapshot.owners);
    // One list each for the module, shared by every owner of it (#20855).
    let module_objects = std::sync::Arc::new(module_object_bindings(source, &module.body));
    let (module_rebound_names, opaque_module_rebound_names) =
        super::module_constants::module_rebound_names(source, &module.body);
    let module_rebound_names = std::sync::Arc::new(module_rebound_names);
    let opaque_module_rebound_names = std::sync::Arc::new(opaque_module_rebound_names);
    let import_time_called =
        super::related_tests::import_time_calls::import_time_called_functions(&module.body);
    let callbacks = super::module_constants::literal_setattr_callbacks(source, &module.body);
    let attributes_read =
        super::related_tests::imported_module_calls::attribute_names_read(&module.body);
    for owner in snapshot.owners.iter_mut().filter(|owner| {
        owner.class_path.is_empty() && matches!(owner.owner_kind, Some(OwnerKind::Function))
    }) {
        owner.class_facts.name_read_as_attribute = attributes_read.contains(&owner.name);
        owner.class_facts.module_objects = module_objects.clone();
        owner.class_facts.module_rebound_names = module_rebound_names.clone();
        owner.class_facts.opaque_module_rebound_names = opaque_module_rebound_names.clone();
        owner.class_facts.import_time_called =
            owner.qualified_name == owner.name && import_time_called.contains(&owner.name);
        owner.class_facts.literal_setattr_callback =
            owner.qualified_name == owner.name && callbacks.contains(&owner.name);
    }
    let class_ancestors: std::collections::BTreeMap<String, Option<std::sync::Arc<Vec<String>>>> =
        super::file_class_ancestry::file_class_ancestors(&module.body)
            .into_iter()
            .map(|(class, ancestors)| (class, ancestors.map(std::sync::Arc::new)))
            .collect();
    // A class itself: a subclass may have no method of its own (#23553).
    for owner in snapshot
        .owners
        .iter_mut()
        .filter(|owner| owner.is_class_definition())
    {
        owner.class_facts.ancestors = class_ancestors.get(&owner.name).cloned().flatten();
    }
    let mut class_descendants = std::collections::BTreeMap::new();
    for owner in snapshot
        .owners
        .iter_mut()
        .filter(|owner| !owner.class_path.is_empty())
    {
        let class = owner.class_path.rsplit('.').next().unwrap_or_default();
        owner.class_facts.ancestors = class_ancestors.get(class).cloned().flatten();
        owner.class_facts.descendants = class_descendants
            .entry(class.to_string())
            .or_insert_with(|| {
                std::sync::Arc::new(super::file_class_ancestry::descendants_of(
                    class,
                    &class_ancestors,
                ))
            })
            .clone();
    }
    // #18358: a name dispatch is read only where `getattr` is the builtin.
    // A write on a method's own object (`setattr(self, key, value)`,
    // `self.__dict__.update(..)`) leaves the builtin alone (#21643).
    if snapshot
        .owners
        .iter()
        .any(|owner| !owner.same_class_dispatch.is_empty())
        && !super::getattr_builtin_gate::getattr_is_the_builtin(source, &module.body)
    {
        for owner in &mut snapshot.owners {
            owner.same_class_dispatch.clear();
        }
    }
    let value_tables: std::collections::HashMap<String, Vec<String>> =
        super::module_callees::module_value_tables(&module.body)
            .into_iter()
            .collect();
    for owner in snapshot
        .owners
        .iter_mut()
        .filter(|owner| !owner.value_refs.is_empty())
    {
        let held: Vec<String> = owner
            .value_refs
            .iter()
            .filter_map(|name| value_tables.get(name))
            .flatten()
            .cloned()
            .collect();
        owner.value_refs.extend(held);
        owner.value_refs.sort();
        owner.value_refs.dedup();
    }
    // Calls through an attribute of a typed receiver (#19633), for the owners
    // whose qualified name is theirs alone in this file.
    let receiver_callees = super::receiver_attribute_calls::receiver_method_callees(
        &module.body,
        &module_rebound_names,
        &imports,
    );
    if !receiver_callees.is_empty() {
        let mut names: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for owner in &snapshot.owners {
            *names.entry(owner.qualified_name.as_str()).or_default() += 1;
        }
        let unique: Vec<bool> = snapshot
            .owners
            .iter()
            .map(|owner| names.get(owner.qualified_name.as_str()) == Some(&1))
            .collect();
        for (owner, unique) in snapshot.owners.iter_mut().zip(unique) {
            let expected = if owner.class_path.is_empty() {
                owner.name.clone()
            } else {
                format!("{}.{}", owner.class_path, owner.name)
            };
            if unique
                && owner.owner_kind.is_some()
                && owner.qualified_name == expected
                && let Some(callees) = receiver_callees.get(&owner.qualified_name)
            {
                owner.class_facts.receiver_method_callees = callees.clone();
            }
        }
    }
    // The enclosing class's routes into a nested class's methods (#20581).
    super::same_class_callees::nested_class::apply_nested_class_entries(
        &module.body,
        snapshot.assigned_attributes.as_deref().unwrap_or_default(),
        &mut snapshot.owners,
    );
    super::blueprint_prefix::apply_blueprint_prefixes(
        &module.body,
        &module_rebound_names,
        &mut snapshot.owners,
    );
    if !is_test_file(file) {
        let route_receivers: Vec<&str> = snapshot
            .owners
            .iter()
            .flat_map(|owner| owner.route_receivers.iter().map(String::as_str))
            .collect();
        snapshot.route_apps = super::route_apps::route_app_facts(
            written,
            &module.body,
            &imports,
            &module_rebound_names,
            &route_receivers,
        );
    }
    mark_rebound_decorators(source, &mut snapshot.owners);
    super::decorator_guidance::mark_pydantic_validators(source, &module.body, &mut snapshot.owners);
    super::cli_subcommand::mark_cli_subcommands(
        source,
        &module.body,
        &imports,
        &mut snapshot.owners,
    );
    snapshot
        .owners
        .push(module_owner(file, source, module_range, &file_imports));
    super::shared_list::reshare_owner_imports(&mut snapshot.owners);
    let module_values = super::module_constants::module_stable_names(source, &module.body);
    let admission = PythonAdmissionContext::of_module(&module.body, &imports, &dotted_dir(file))
        .with_swallowing_wrappers(source, &module.body, &imports);
    let module_import_context = TestImportContext {
        body: &imports,
        definition: &[],
        module_values: &module_values,
        module_statements: &module.body,
        standard_unittest_root: None,
        almost_unittest_root: None,
        subclassed: false,
        async_case: false,
        assumed: None,
        admission: &admission,
    };
    collect_tests_from_statements(
        file,
        source,
        &module.body,
        None,
        false,
        module_import_context,
        &mut snapshot.tests,
    );
    // The tests of classes that only the workspace pass can call unittest
    // cases (#21496). They take every module-level pass below, then move to
    // `imported_base_tests` at the end.
    let certain_tests = snapshot.tests.len();
    if is_test_file(file) {
        let (assumed, classes) =
            super::owners_tests::classes_with_imported_bases(&module.body, &imports);
        if !classes.is_empty() {
            collect_tests_from_statements(
                file,
                source,
                &module.body,
                None,
                false,
                TestImportContext {
                    assumed: Some(&assumed),
                    ..module_import_context
                },
                &mut snapshot.tests,
            );
            snapshot.imported_base_tests.classes = classes;
        }
    }
    let assumed_names: Vec<String> = snapshot.tests[certain_tests..]
        .iter()
        .map(|test| test.qualified_name.clone())
        .collect();
    super::owners_tests::apply_replaced_checks(source, &module.body, &mut snapshot.tests);
    // A sibling module's class may inherit this module's mixins (#17852).
    // Their tests take every module-level pass below with this module's own
    // tests, then move to `exported_mixin_tests` at the end.
    let own_tests = snapshot.tests.len();
    let mut exported_names = Vec::new();
    if is_test_file(file) {
        collect_exported_mixin_tests(
            file,
            source,
            &module.body,
            module_import_context,
            &mut snapshot.tests,
            &mut snapshot.overriding_mixins,
        );
        exported_names = snapshot.tests[own_tests..]
            .iter()
            .map(|test| test.qualified_name.clone())
            .collect();
        snapshot.imported_mixin_uses = imported_mixin_uses(
            file,
            source,
            &module.body,
            &module_values,
            &super::test_activation::module_controls(
                source,
                &module.body,
                &imports,
                &module_values,
                super::owners_tests::module_case_ids_unresolved(
                    file,
                    &module.body,
                    super::parametrize::ParametrizeScope {
                        imports: &[],
                        module_values: &module_values,
                        class_names: &[],
                        class_opaque: false,
                        module_source: Some(source),
                        module_statements: Some(&module.body),
                    },
                ),
            ),
        );
        snapshot.generated_machines =
            super::generated_machine::collect_generated_machines(source, &module.body, &imports);
    }
    // After the exported mixin tests join: their bodies read this module too.
    let module_classes =
        std::sync::Arc::new(super::local_receivers::plain_module_classes(&module.body));
    for test in &mut snapshot.tests {
        test.module_classes = std::sync::Arc::clone(&module_classes);
    }
    snapshot.fixtures = super::fixtures::collect_fixture_defs(file, source, &module.body, &imports);
    snapshot.fixture_side_effects =
        super::fixtures::collect_fixture_side_effects(source, &module.body, &imports);
    snapshot.substitution_scope = super::fixture_substitution::collect_substitution_scope(
        source,
        &module.body,
        &imports,
        file.file_name().and_then(|name| name.to_str()) == Some("conftest.py"),
    );
    snapshot.helper_module =
        super::helper_assertions::collect_helper_module(file, source, &module.body);
    snapshot.conftest_implicit_setup = file.file_name().and_then(|name| name.to_str())
        == Some("conftest.py")
        && super::admission::conftest_installs_implicit_setup(&module.body);
    snapshot.conftest_declares_fixture_or_hook = snapshot.conftest_implicit_setup
        || (file.file_name().and_then(|name| name.to_str()) == Some("conftest.py")
            && (!snapshot.fixtures.is_empty()
                || declares_renamed_or_any_fixture(&module.body)
                || super::admission::module_level_effects(source, &module.body)
                || module.body.iter().any(|statement| match statement {
                    Stmt::FunctionDef(function) => function.name.as_str().starts_with("pytest_"),
                    Stmt::AsyncFunctionDef(function) => {
                        function.name.as_str().starts_with("pytest_")
                    }
                    _ => false,
                })));
    let module_approx_bands =
        super::approx_behind_name::module_approx_band_constants(source, &module.body, &imports);
    with_module_rebinding(
        source,
        &module.body,
        &module_constants,
        &module_approx_bands,
        &mut snapshot.tests,
    );
    super::test_activation::apply_module_controls(
        source,
        &module.body,
        &imports,
        &module_values,
        !snapshot.tests.is_empty()
            && super::owners_tests::module_case_ids_unresolved(
                file,
                &module.body,
                super::parametrize::ParametrizeScope {
                    imports: &[],
                    module_values: &module_values,
                    class_names: &[],
                    class_opaque: false,
                    module_source: Some(source),
                    module_statements: Some(&module.body),
                },
            ),
        &mut snapshot.tests,
    );
    super::test_activation::apply_local_stub_decorators(
        &module.body,
        &module_values,
        &mut snapshot.tests,
    );
    super::test_activation::withhold_shadowed_skips(&module.body, &mut snapshot.tests);
    // Module-wide reach facts are read only through the tests, so a file
    // without tests skips the whole-module passes (#19567 review).
    if !snapshot.tests.is_empty() {
        let setup_reach = super::admission::module_setup_reach(source, &module.body, &imports);
        let header_reach = super::admission::module_header_effects(source, &module.body, &imports);
        let outside_test_names =
            super::constant_arithmetic::names_outside_tests(source, &module.body)
                .map(std::sync::Arc::new);
        // A function of the file that nothing runs holds no call of its own
        // (#22204); the file as written keeps its names in `outside_test_names`.
        let unrun = super::helper_inline::functions_nothing_runs(source, &module.body);
        let names_outside_read_helpers = (!unrun.is_empty())
            .then(|| {
                super::constant_arithmetic::names_outside_tests_and(source, &module.body, &unrun)
            })
            .flatten()
            .map(std::sync::Arc::new);
        let helper_names = std::sync::Arc::new(super::admission::module_helper_names(&module.body));
        let helpers_wired = super::admission::module_helpers_wired(source, &module.body);
        let route_clients = std::sync::Arc::new(super::route_client::module_route_clients(
            source,
            &module.body,
        ));
        let import_parts =
            std::sync::Arc::new(super::constant_arithmetic::import_parts(file, &module.body));
        for test in &mut snapshot.tests {
            test.constant_rebinding.import_parts = import_parts.clone();
            test.constant_rebinding.module_route_clients = route_clients.clone();
            test.constant_rebinding.helper_names = helper_names.clone();
            test.constant_rebinding.helpers_wired |= helpers_wired;
            test.constant_rebinding.implicit_reach |= setup_reach;
            test.constant_rebinding.setup_reach |= setup_reach;
            test.constant_rebinding.header_reach |= header_reach;
            test.constant_rebinding.outside_test_names = outside_test_names.clone();
            if names_outside_read_helpers.is_some() {
                test.constant_rebinding.names_outside_read_helpers =
                    names_outside_read_helpers.clone();
            }
        }
        super::value_helpers::attach_value_helpers(
            file,
            written,
            &module.body,
            &imports,
            &mut snapshot.tests,
        );
        // The helper half of `implicit_reach` is per test (#19567).
        super::admission::mark_helper_reach(source, &module.body, &mut snapshot.tests);
    }
    super::oracles::unittest_list::withhold_modified_oracles(&mut snapshot.tests);
    super::bound_receiver_guard::attach_replacing_helpers(
        written,
        &module.body,
        &mut snapshot.tests,
    );
    if !snapshot.tests.is_empty() {
        super::bound_receiver_guard::attach_setup_replacements(
            source,
            &module.body,
            &imports,
            &mut snapshot.tests,
        );
    }
    collect_source_facts_from_statements(
        file,
        source,
        &module.body,
        None,
        None,
        &mut snapshot.facts,
    );
    collect_docstring_line_ranges(source, &module.body, &mut snapshot.docstring_line_ranges);
    collect_import_line_ranges(source, &module.body, &mut snapshot.import_line_ranges);
    // The workspace keeps a test file's tests and every other file's owners,
    // so each file answers only the pass that reads what it keeps: star
    // exports for owners, known-equality helpers for tests. The credit pass
    // reads helpers from the file as written, and this parse is of that file.
    if workspace {
        if is_test_file(file) {
            super::known_equality_helpers::prove_known_equality_helpers(
                written,
                Some(&module.body),
                &mut snapshot.tests,
            );
            snapshot.derived_bindings =
                Some(super::derived_expectation::FileBindings::read(&module.body));
        } else {
            snapshot.star_facts = Some(super::reexports::primed_star_facts_of(
                written,
                Some(&module.body),
                &super::reexports::star_export_names(&snapshot.owners),
            ));
        }
    }
    // Every pass above keeps the tests in place; were that ever to change,
    // drop the exported tests rather than misfile one (fail closed).
    let exported = snapshot
        .tests
        .split_off(own_tests.min(snapshot.tests.len()));
    if exported
        .iter()
        .map(|test| &test.qualified_name)
        .eq(exported_names.iter())
    {
        snapshot.exported_mixin_tests = exported;
    }
    let assumed = snapshot
        .tests
        .split_off(certain_tests.min(snapshot.tests.len()));
    if assumed
        .iter()
        .map(|test| &test.qualified_name)
        .eq(assumed_names.iter())
    {
        snapshot.imported_base_tests.tests = assumed;
    }
    snapshot
}

/// Collects the line spans of `import` and `from ... import` statements in
/// every scope, including function-local and `if TYPE_CHECKING:` imports.
fn collect_import_line_ranges(
    source: &SourceText<'_>,
    statements: &[Stmt],
    out: &mut Vec<RangeInclusive<usize>>,
) {
    for statement in statements {
        match statement {
            Stmt::Import(_) | Stmt::ImportFrom(_) => {
                let range = statement.range();
                out.push(line_for_range_start(source, range)..=line_for_range_end(source, range));
            }
            Stmt::FunctionDef(function) => collect_import_line_ranges(source, &function.body, out),
            Stmt::AsyncFunctionDef(function) => {
                collect_import_line_ranges(source, &function.body, out);
            }
            Stmt::ClassDef(class) => collect_import_line_ranges(source, &class.body, out),
            Stmt::If(statement) => {
                collect_import_line_ranges(source, &statement.body, out);
                collect_import_line_ranges(source, &statement.orelse, out);
            }
            Stmt::For(statement) => {
                collect_import_line_ranges(source, &statement.body, out);
                collect_import_line_ranges(source, &statement.orelse, out);
            }
            Stmt::AsyncFor(statement) => {
                collect_import_line_ranges(source, &statement.body, out);
                collect_import_line_ranges(source, &statement.orelse, out);
            }
            Stmt::While(statement) => {
                collect_import_line_ranges(source, &statement.body, out);
                collect_import_line_ranges(source, &statement.orelse, out);
            }
            Stmt::With(statement) => collect_import_line_ranges(source, &statement.body, out),
            Stmt::AsyncWith(statement) => collect_import_line_ranges(source, &statement.body, out),
            Stmt::Try(statement) => {
                collect_import_line_ranges(source, &statement.body, out);
                for handler in &statement.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_import_line_ranges(source, &handler.body, out);
                }
                collect_import_line_ranges(source, &statement.orelse, out);
                collect_import_line_ranges(source, &statement.finalbody, out);
            }
            Stmt::TryStar(statement) => {
                collect_import_line_ranges(source, &statement.body, out);
                for handler in &statement.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    collect_import_line_ranges(source, &handler.body, out);
                }
                collect_import_line_ranges(source, &statement.orelse, out);
                collect_import_line_ranges(source, &statement.finalbody, out);
            }
            Stmt::Match(statement) => {
                for case in &statement.cases {
                    collect_import_line_ranges(source, &case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// Collects the line spans of plain string statements: docstrings, attribute
/// docstrings (PEP 257) and any other string that stands as a statement of its
/// own. Python evaluates such a string to nothing, wherever it stands in a
/// body. Assigned strings and f-strings are not collected, even when they use
/// triple quotes: they carry a value or run code.
fn collect_docstring_line_ranges(
    source: &SourceText<'_>,
    body: &[Stmt],
    out: &mut Vec<RangeInclusive<usize>>,
) {
    for statement in body {
        if let Stmt::Expr(expr_stmt) = statement
            && matches!(
                expr_stmt.value.as_ref(),
                Expr::Constant(constant) if matches!(&constant.value, ast::Constant::Str(_))
            )
        {
            push_docstring_only_line_ranges(source, expr_stmt.value.range(), out);
        }
        collect_nested_docstrings(source, statement, out);
    }
}

/// Adds only physical lines whose non-whitespace content is wholly inside the
/// docstring token. A docstring may share a line with behavioral code through a
/// semicolon; such boundary lines must remain analyzable.
fn push_docstring_only_line_ranges(
    source: &SourceText<'_>,
    range: TextRange,
    out: &mut Vec<RangeInclusive<usize>>,
) {
    let start_offset = usize::from(range.start());
    let end_offset = usize::from(range.end());
    let start_line = line_for_range_start(source, range);
    let end_line = line_for_range_end(source, range);
    let start_line_offset = source[..start_offset]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let end_line_offset = source[end_offset..]
        .find('\n')
        .map_or(source.len(), |offset| end_offset + offset);
    let prefix_is_whitespace = source[start_line_offset..start_offset].trim().is_empty();
    let suffix_is_whitespace = source[end_offset..end_line_offset].trim().is_empty();

    if start_line == end_line {
        if prefix_is_whitespace && suffix_is_whitespace {
            out.push(start_line..=end_line);
        }
        return;
    }

    let first_safe_line = if prefix_is_whitespace {
        start_line
    } else {
        start_line + 1
    };
    let last_safe_line = if suffix_is_whitespace {
        end_line
    } else {
        end_line.saturating_sub(1)
    };
    if first_safe_line <= last_safe_line {
        out.push(first_safe_line..=last_safe_line);
    }
}

fn collect_nested_docstrings(
    source: &SourceText<'_>,
    statement: &Stmt,
    out: &mut Vec<RangeInclusive<usize>>,
) {
    match statement {
        Stmt::FunctionDef(function) => {
            collect_docstring_line_ranges(source, &function.body, out);
        }
        Stmt::AsyncFunctionDef(function) => {
            collect_docstring_line_ranges(source, &function.body, out);
        }
        Stmt::ClassDef(class) => {
            collect_docstring_line_ranges(source, &class.body, out);
        }
        Stmt::If(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
            collect_docstring_line_ranges(source, &statement.orelse, out);
        }
        Stmt::For(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
            collect_docstring_line_ranges(source, &statement.orelse, out);
        }
        Stmt::AsyncFor(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
            collect_docstring_line_ranges(source, &statement.orelse, out);
        }
        Stmt::While(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
            collect_docstring_line_ranges(source, &statement.orelse, out);
        }
        Stmt::With(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
        }
        Stmt::AsyncWith(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
        }
        Stmt::Try(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
            for handler in &statement.handlers {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                collect_docstring_line_ranges(source, &handler.body, out);
            }
            collect_docstring_line_ranges(source, &statement.orelse, out);
            collect_docstring_line_ranges(source, &statement.finalbody, out);
        }
        Stmt::TryStar(statement) => {
            collect_docstring_line_ranges(source, &statement.body, out);
            for handler in &statement.handlers {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                collect_docstring_line_ranges(source, &handler.body, out);
            }
            collect_docstring_line_ranges(source, &statement.orelse, out);
            collect_docstring_line_ranges(source, &statement.finalbody, out);
        }
        Stmt::Match(statement) => {
            for case in &statement.cases {
                collect_docstring_line_ranges(source, &case.body, out);
            }
        }
        _ => {}
    }
}

pub(super) fn source_fact_snapshot_observation(facts: &PythonSourceFacts) -> usize {
    let mut score = facts.file.components().count() + facts.language.len();
    score = score.saturating_add(facts.owners.len());
    score = score.saturating_add(facts.tests.len());
    score = score.saturating_add(facts.docstring_line_ranges.len());
    for fact in &facts.facts {
        score = score.saturating_add(fact.kind.as_str().len());
        score = score.saturating_add(fact.file.components().count());
        score = score.saturating_add(fact.owner.as_deref().unwrap_or_default().len());
        score = score.saturating_add(fact.start_line);
        score = score.saturating_add(fact.end_line);
        score = score.saturating_add(fact.start_byte);
        score = score.saturating_add(fact.end_byte);
        score = score.saturating_add(fact.text.len());
    }
    for limitation in &facts.limitations {
        score = score.saturating_add(limitation.kind.as_str().len());
        score = score.saturating_add(limitation.evidence.len());
        score = score.saturating_add(limitation.missing.len());
    }
    score
}

fn push_source_fact(
    out: &mut Vec<PythonSourceFact>,
    file: &Path,
    source: &SourceText<'_>,
    kind: PythonSourceFactKind,
    owner: Option<&str>,
    range: TextRange,
) {
    out.push(PythonSourceFact {
        kind,
        file: file.to_path_buf(),
        owner: owner.map(str::to_string),
        start_line: line_for_range_start(source, range),
        end_line: line_for_range_end(source, range),
        start_byte: usize::from(range.start()),
        end_byte: usize::from(range.end()),
        text: text_for_range(source, range).trim().to_string(),
    });
}

fn collect_source_facts_from_statements(
    file: &Path,
    source: &SourceText<'_>,
    statements: &[Stmt],
    class_context: Option<&str>,
    current_owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => {
                collect_source_facts_from_function(
                    PythonFunctionSourceContext {
                        file,
                        source,
                        class_context,
                        name: function.name.as_str(),
                        range: function.range,
                        args: &function.args,
                        decorators: &function.decorator_list,
                        body: &function.body,
                    },
                    out,
                );
            }
            Stmt::AsyncFunctionDef(function) => {
                collect_source_facts_from_function(
                    PythonFunctionSourceContext {
                        file,
                        source,
                        class_context,
                        name: function.name.as_str(),
                        range: function.range,
                        args: &function.args,
                        decorators: &function.decorator_list,
                        body: &function.body,
                    },
                    out,
                );
            }
            Stmt::ClassDef(class) => {
                let owner = current_owner.unwrap_or(class.name.as_str());
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Class,
                    Some(owner),
                    class.range,
                );
                for decorator in &class.decorator_list {
                    collect_decorator_fact(file, source, decorator, Some(owner), out);
                }
                collect_source_facts_from_statements(
                    file,
                    source,
                    &class.body,
                    Some(class.name.as_str()),
                    Some(class.name.as_str()),
                    out,
                );
            }
            Stmt::Return(return_stmt) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Return,
                    current_owner,
                    return_stmt.range,
                );
                if let Some(value) = &return_stmt.value {
                    collect_source_facts_from_expr(file, source, value, current_owner, out);
                }
            }
            Stmt::Raise(raise_stmt) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Raise,
                    current_owner,
                    raise_stmt.range,
                );
                if let Some(exc) = &raise_stmt.exc {
                    collect_source_facts_from_expr(file, source, exc, current_owner, out);
                }
                if let Some(cause) = &raise_stmt.cause {
                    collect_source_facts_from_expr(file, source, cause, current_owner, out);
                }
            }
            Stmt::If(if_stmt) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Predicate,
                    current_owner,
                    if_stmt.test.range(),
                );
                collect_source_facts_from_expr(file, source, &if_stmt.test, current_owner, out);
                collect_source_facts_from_statements(
                    file,
                    source,
                    &if_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &if_stmt.orelse,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::While(while_stmt) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Predicate,
                    current_owner,
                    while_stmt.test.range(),
                );
                collect_source_facts_from_expr(file, source, &while_stmt.test, current_owner, out);
                collect_source_facts_from_statements(
                    file,
                    source,
                    &while_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &while_stmt.orelse,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::For(for_stmt) => {
                collect_source_facts_from_expr(file, source, &for_stmt.target, current_owner, out);
                collect_source_facts_from_expr(file, source, &for_stmt.iter, current_owner, out);
                collect_source_facts_from_statements(
                    file,
                    source,
                    &for_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &for_stmt.orelse,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::AsyncFor(for_stmt) => {
                collect_source_facts_from_expr(file, source, &for_stmt.target, current_owner, out);
                collect_source_facts_from_expr(file, source, &for_stmt.iter, current_owner, out);
                collect_source_facts_from_statements(
                    file,
                    source,
                    &for_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &for_stmt.orelse,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::Match(match_stmt) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Predicate,
                    current_owner,
                    match_stmt.subject.range(),
                );
                collect_source_facts_from_expr(
                    file,
                    source,
                    &match_stmt.subject,
                    current_owner,
                    out,
                );
                for case in &match_stmt.cases {
                    if let Some(guard) = &case.guard {
                        collect_source_facts_from_expr(file, source, guard, current_owner, out);
                    }
                    collect_source_facts_from_statements(
                        file,
                        source,
                        &case.body,
                        class_context,
                        current_owner,
                        out,
                    );
                }
            }
            Stmt::Assign(assign) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Assignment,
                    current_owner,
                    assign.range,
                );
                for target in &assign.targets {
                    collect_assignment_target_facts(file, source, target, current_owner, out);
                }
                collect_source_facts_from_expr(file, source, &assign.value, current_owner, out);
            }
            Stmt::AnnAssign(assign) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Assignment,
                    current_owner,
                    assign.range,
                );
                collect_assignment_target_facts(file, source, &assign.target, current_owner, out);
                collect_source_facts_from_expr(
                    file,
                    source,
                    &assign.annotation,
                    current_owner,
                    out,
                );
                if let Some(value) = &assign.value {
                    collect_source_facts_from_expr(file, source, value, current_owner, out);
                }
            }
            Stmt::AugAssign(assign) => {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::Assignment,
                    current_owner,
                    assign.range,
                );
                collect_assignment_target_facts(file, source, &assign.target, current_owner, out);
                collect_source_facts_from_expr(file, source, &assign.value, current_owner, out);
            }
            Stmt::Expr(expr_stmt) => {
                collect_source_facts_from_expr(file, source, &expr_stmt.value, current_owner, out);
            }
            Stmt::With(with_stmt) => {
                for item in &with_stmt.items {
                    collect_source_facts_from_expr(
                        file,
                        source,
                        &item.context_expr,
                        current_owner,
                        out,
                    );
                    if let Some(optional_vars) = &item.optional_vars {
                        collect_assignment_target_facts(
                            file,
                            source,
                            optional_vars,
                            current_owner,
                            out,
                        );
                    }
                }
                collect_source_facts_from_statements(
                    file,
                    source,
                    &with_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::AsyncWith(with_stmt) => {
                for item in &with_stmt.items {
                    collect_source_facts_from_expr(
                        file,
                        source,
                        &item.context_expr,
                        current_owner,
                        out,
                    );
                    if let Some(optional_vars) = &item.optional_vars {
                        collect_assignment_target_facts(
                            file,
                            source,
                            optional_vars,
                            current_owner,
                            out,
                        );
                    }
                }
                collect_source_facts_from_statements(
                    file,
                    source,
                    &with_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::Try(try_stmt) => {
                collect_source_facts_from_statements(
                    file,
                    source,
                    &try_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_except_handlers(
                    file,
                    source,
                    &try_stmt.handlers,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &try_stmt.orelse,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &try_stmt.finalbody,
                    class_context,
                    current_owner,
                    out,
                );
            }
            Stmt::TryStar(try_stmt) => {
                collect_source_facts_from_statements(
                    file,
                    source,
                    &try_stmt.body,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_except_handlers(
                    file,
                    source,
                    &try_stmt.handlers,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &try_stmt.orelse,
                    class_context,
                    current_owner,
                    out,
                );
                collect_source_facts_from_statements(
                    file,
                    source,
                    &try_stmt.finalbody,
                    class_context,
                    current_owner,
                    out,
                );
            }
            _ => {}
        }
    }
}

struct PythonFunctionSourceContext<'a> {
    file: &'a Path,
    source: &'a SourceText<'a>,
    class_context: Option<&'a str>,
    name: &'a str,
    range: TextRange,
    args: &'a ast::Arguments,
    decorators: &'a [Expr],
    body: &'a [Stmt],
}

fn collect_source_facts_from_function(
    context: PythonFunctionSourceContext<'_>,
    out: &mut Vec<PythonSourceFact>,
) {
    let qualified_name = context
        .class_context
        .map(|class| format!("{class}.{}", context.name))
        .unwrap_or_else(|| context.name.to_string());
    let kind = if context.class_context.is_some() {
        PythonSourceFactKind::Method
    } else {
        PythonSourceFactKind::Function
    };
    push_source_fact(
        out,
        context.file,
        context.source,
        kind,
        Some(&qualified_name),
        context.range,
    );
    for decorator in context.decorators {
        collect_decorator_fact(
            context.file,
            context.source,
            decorator,
            Some(&qualified_name),
            out,
        );
    }
    collect_parameter_facts(
        context.file,
        context.source,
        context.args,
        Some(&qualified_name),
        out,
    );
    collect_source_facts_from_statements(
        context.file,
        context.source,
        context.body,
        context.class_context,
        Some(&qualified_name),
        out,
    );
}

fn collect_decorator_fact(
    file: &Path,
    source: &SourceText<'_>,
    decorator: &Expr,
    owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    push_source_fact(
        out,
        file,
        source,
        PythonSourceFactKind::Decorator,
        owner,
        decorator.range(),
    );
    collect_source_facts_from_expr(file, source, decorator, owner, out);
}

fn collect_parameter_facts(
    file: &Path,
    source: &SourceText<'_>,
    args: &ast::Arguments,
    owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    for arg in args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
    {
        push_source_fact(
            out,
            file,
            source,
            PythonSourceFactKind::Parameter,
            owner,
            arg.def.range,
        );
        if let Some(annotation) = &arg.def.annotation {
            collect_source_facts_from_expr(file, source, annotation, owner, out);
        }
        if let Some(default) = &arg.default {
            collect_source_facts_from_expr(file, source, default, owner, out);
        }
    }
    if let Some(arg) = &args.vararg {
        push_source_fact(
            out,
            file,
            source,
            PythonSourceFactKind::Parameter,
            owner,
            arg.range,
        );
    }
    if let Some(arg) = &args.kwarg {
        push_source_fact(
            out,
            file,
            source,
            PythonSourceFactKind::Parameter,
            owner,
            arg.range,
        );
    }
}

fn collect_assignment_target_facts(
    file: &Path,
    source: &SourceText<'_>,
    target: &Expr,
    owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    if let Expr::Attribute(attribute) = target {
        push_source_fact(
            out,
            file,
            source,
            PythonSourceFactKind::AttributeWrite,
            owner,
            attribute.range,
        );
    }
    collect_source_facts_from_expr(file, source, target, owner, out);
}

fn collect_source_facts_from_except_handlers(
    file: &Path,
    source: &SourceText<'_>,
    handlers: &[ast::ExceptHandler],
    class_context: Option<&str>,
    current_owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    for handler in handlers {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        if let Some(type_expr) = &handler.type_ {
            collect_source_facts_from_expr(file, source, type_expr, current_owner, out);
        }
        collect_source_facts_from_statements(
            file,
            source,
            &handler.body,
            class_context,
            current_owner,
            out,
        );
    }
}

fn collect_source_facts_from_expr(
    file: &Path,
    source: &SourceText<'_>,
    expr: &Expr,
    owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    match expr {
        Expr::BoolOp(bool_op) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::BooleanExpression,
                owner,
                bool_op.range,
            );
            for value in &bool_op.values {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::NamedExpr(named) => {
            collect_assignment_target_facts(file, source, &named.target, owner, out);
            collect_source_facts_from_expr(file, source, &named.value, owner, out);
        }
        Expr::BinOp(bin_op) => {
            collect_source_facts_from_expr(file, source, &bin_op.left, owner, out);
            collect_source_facts_from_expr(file, source, &bin_op.right, owner, out);
        }
        Expr::UnaryOp(unary) => {
            collect_source_facts_from_expr(file, source, &unary.operand, owner, out);
        }
        Expr::Lambda(lambda) => {
            collect_parameter_facts(file, source, &lambda.args, owner, out);
            collect_source_facts_from_expr(file, source, &lambda.body, owner, out);
        }
        Expr::IfExp(if_exp) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::Predicate,
                owner,
                if_exp.test.range(),
            );
            collect_source_facts_from_expr(file, source, &if_exp.test, owner, out);
            collect_source_facts_from_expr(file, source, &if_exp.body, owner, out);
            collect_source_facts_from_expr(file, source, &if_exp.orelse, owner, out);
        }
        Expr::Dict(dict) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::DictLiteral,
                owner,
                dict.range,
            );
            for key in dict.keys.iter().flatten() {
                collect_source_facts_from_expr(file, source, key, owner, out);
            }
            for value in &dict.values {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::Set(set) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::SetLiteral,
                owner,
                set.range,
            );
            for value in &set.elts {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::ListComp(list_comp) => {
            collect_source_facts_from_expr(file, source, &list_comp.elt, owner, out);
            collect_source_facts_from_comprehensions(
                file,
                source,
                &list_comp.generators,
                owner,
                out,
            );
        }
        Expr::SetComp(set_comp) => {
            collect_source_facts_from_expr(file, source, &set_comp.elt, owner, out);
            collect_source_facts_from_comprehensions(
                file,
                source,
                &set_comp.generators,
                owner,
                out,
            );
        }
        Expr::DictComp(dict_comp) => {
            collect_source_facts_from_expr(file, source, &dict_comp.key, owner, out);
            collect_source_facts_from_expr(file, source, &dict_comp.value, owner, out);
            collect_source_facts_from_comprehensions(
                file,
                source,
                &dict_comp.generators,
                owner,
                out,
            );
        }
        Expr::GeneratorExp(generator) => {
            collect_source_facts_from_expr(file, source, &generator.elt, owner, out);
            collect_source_facts_from_comprehensions(
                file,
                source,
                &generator.generators,
                owner,
                out,
            );
        }
        Expr::Await(await_expr) => {
            collect_source_facts_from_expr(file, source, &await_expr.value, owner, out);
        }
        Expr::Yield(yield_expr) => {
            if let Some(value) = &yield_expr.value {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::YieldFrom(yield_expr) => {
            collect_source_facts_from_expr(file, source, &yield_expr.value, owner, out);
        }
        Expr::Compare(compare) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::Comparison,
                owner,
                compare.range,
            );
            collect_source_facts_from_expr(file, source, &compare.left, owner, out);
            for comparator in &compare.comparators {
                collect_source_facts_from_expr(file, source, comparator, owner, out);
            }
        }
        Expr::Call(call) => {
            let call_name = expr_full_name(call.func.as_ref());
            if call_name.as_deref() == Some("print") {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::PrintCall,
                    owner,
                    call.range,
                );
            }
            if call_name.as_deref().is_some_and(is_log_call_name) {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::LogCall,
                    owner,
                    call.range,
                );
            }
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::Call,
                owner,
                call.range,
            );
            collect_source_facts_from_expr(file, source, &call.func, owner, out);
            for arg in &call.args {
                collect_source_facts_from_expr(file, source, arg, owner, out);
            }
            for keyword in &call.keywords {
                collect_source_facts_from_expr(file, source, &keyword.value, owner, out);
            }
        }
        Expr::FormattedValue(formatted) => {
            collect_source_facts_from_expr(file, source, &formatted.value, owner, out);
            if let Some(format_spec) = &formatted.format_spec {
                collect_source_facts_from_expr(file, source, format_spec, owner, out);
            }
        }
        Expr::JoinedStr(joined) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::StringLiteral,
                owner,
                joined.range,
            );
            for value in &joined.values {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::Constant(constant) => {
            if matches!(&constant.value, ast::Constant::Str(_)) {
                push_source_fact(
                    out,
                    file,
                    source,
                    PythonSourceFactKind::StringLiteral,
                    owner,
                    constant.range,
                );
            }
        }
        Expr::Attribute(attribute) => {
            collect_source_facts_from_expr(file, source, &attribute.value, owner, out);
        }
        Expr::Subscript(subscript) => {
            collect_source_facts_from_expr(file, source, &subscript.value, owner, out);
            collect_source_facts_from_expr(file, source, &subscript.slice, owner, out);
        }
        Expr::Starred(starred) => {
            collect_source_facts_from_expr(file, source, &starred.value, owner, out);
        }
        Expr::List(list) => {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::ListLiteral,
                owner,
                list.range,
            );
            for value in &list.elts {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::Tuple(tuple) => {
            for value in &tuple.elts {
                collect_source_facts_from_expr(file, source, value, owner, out);
            }
        }
        Expr::Slice(slice) => {
            if let Some(lower) = &slice.lower {
                collect_source_facts_from_expr(file, source, lower, owner, out);
            }
            if let Some(upper) = &slice.upper {
                collect_source_facts_from_expr(file, source, upper, owner, out);
            }
            if let Some(step) = &slice.step {
                collect_source_facts_from_expr(file, source, step, owner, out);
            }
        }
        Expr::Name(_) => {}
    }
}

fn collect_source_facts_from_comprehensions(
    file: &Path,
    source: &SourceText<'_>,
    comprehensions: &[ast::Comprehension],
    owner: Option<&str>,
    out: &mut Vec<PythonSourceFact>,
) {
    for comprehension in comprehensions {
        collect_assignment_target_facts(file, source, &comprehension.target, owner, out);
        collect_source_facts_from_expr(file, source, &comprehension.iter, owner, out);
        for guard in &comprehension.ifs {
            push_source_fact(
                out,
                file,
                source,
                PythonSourceFactKind::Predicate,
                owner,
                guard.range(),
            );
            collect_source_facts_from_expr(file, source, guard, owner, out);
        }
    }
}

fn is_log_call_name(name: &str) -> bool {
    matches!(
        name.rsplit('.').next(),
        Some("debug" | "info" | "warning" | "warn" | "error" | "exception" | "critical" | "log")
    ) && (name.starts_with("logging.") || name.starts_with("logger."))
}

/// The dotted directory of a source file: `e2e/api` for `e2e/api/test_m.py`
/// reads `e2e.api`; a file at the root reads "".
fn dotted_dir(file: &Path) -> String {
    file.parent()
        .map(|dir| {
            dir.components()
                .filter_map(|component| match component {
                    std::path::Component::Normal(part) => part.to_str(),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(".")
        })
        .unwrap_or_default()
}

/// Records, per owner, the decorators whose first name segment the file binds
/// anywhere other than the one typing import, so an import match is not
/// trusted for them (`def final`, `final = ...`, a nested or class-scope
/// rebind, a tuple or loop target, a `try`/`except` import fallback).
///
/// This is deliberately a lexical, fail-closed screen rather than a scope
/// analysis: the name must occur only on `@name...` decorator lines and on
/// `typing`/`typing_extensions` import statements. A star import from another
/// module, or any decorator the screen cannot read as a plain dotted name
/// (`@registry["x"]`, `@(lambda f: g)`), withholds trust for the whole file.
fn mark_rebound_decorators(source: &str, owners: &mut [PythonOwner]) {
    let distrust_all = typing_markers_distrusted(source);
    for owner in owners {
        let rebound: Vec<String> = owner
            .decorators
            .iter()
            .filter(|decorator| {
                let first = decorator.split('.').next().unwrap_or_default();
                distrust_all || name_bound_outside_typing_import(source, first)
            })
            .cloned()
            .collect();
        owner.unplain_decorators.extend(rebound);
    }
}

/// Whether a decorator line or star import makes any marker unprovable.
fn typing_markers_distrusted(source: &str) -> bool {
    // A lone carriage return is a Python line break `str::lines` does not see.
    if source
        .match_indices('\r')
        .any(|(at, _)| source.as_bytes().get(at + 1) != Some(&b'\n'))
    {
        return true;
    }
    source.lines().any(|line| {
        let line = line.trim_start();
        if let Some(rest) = line.strip_prefix('@') {
            return !is_plain_decorator(rest.split('#').next().unwrap_or_default().trim());
        }
        // A star import anywhere on the line (`import os; from m import *`,
        // `if x: from m import *`) may shadow a marker; so may one split by a
        // backslash continuation.
        (contains_word(line, "import")
            && (line.contains('*') || line.trim_end().ends_with('\\'))
            && !is_typing_import_line(line))
            || line.starts_with('*')
    })
}

/// A decorator that is a dotted name, optionally followed by one call whose
/// parentheses close at the end of the line (`name`, `a.b`, `name(...)`).
/// Anything else (`name(x)[0]`, `name(x) if c else y`, a multi-line call, a
/// subscript, a lambda) cannot be read, so the file is not trusted.
fn is_plain_decorator(text: &str) -> bool {
    let head_end = text.find('(').unwrap_or(text.len());
    let head = &text[..head_end];
    let plain_head = !head.is_empty()
        && !head.starts_with('.')
        && !head.ends_with('.')
        && head
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '.');
    if !plain_head {
        return false;
    }
    let call = &text[head_end..];
    if call.is_empty() {
        return true;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let chars: Vec<(usize, char)> = call.char_indices().collect();
    for (at, &(index, c)) in chars.iter().enumerate() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            // Triple-quoted strings are not parsed: the line is unreadable.
            '\'' | '"' => {
                if chars.get(at + 1).is_some_and(|&(_, next)| next == c)
                    && chars.get(at + 2).is_some_and(|&(_, next)| next == c)
                {
                    return false;
                }
                quote = Some(c);
            }
            '(' => depth += 1,
            ')' => {
                depth = match depth.checked_sub(1) {
                    Some(depth) => depth,
                    None => return false,
                };
                if depth == 0 && index + 1 != call.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0 && quote.is_none()
}

fn is_typing_import_line(line: &str) -> bool {
    let module_import = ["import typing", "import typing_extensions"]
        .iter()
        .any(|prefix| {
            line.strip_prefix(prefix).is_some_and(|rest| {
                !rest.starts_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
            })
        });
    (line.starts_with("from typing import")
        || line.starts_with("from typing_extensions import")
        || module_import)
        && !line.contains(';')
}

fn name_bound_outside_typing_import(source: &str, name: &str) -> bool {
    let mut in_typing_block = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        // Parentheses in a trailing comment must not open or close the block.
        let code = trimmed.split('#').next().unwrap_or_default();
        let mut scanned = line;
        let allowed = if in_typing_block {
            if let Some(close) = code.find(')') {
                // Only text before the closing parenthesis belongs to the import.
                in_typing_block = false;
                scanned = &code[close + 1..];
                false
            } else {
                true
            }
        } else if is_typing_import_line(trimmed) {
            if code.contains('(') && !code.contains(')') {
                in_typing_block = true;
            }
            true
        } else if let Some(rest) = trimmed.strip_prefix('@') {
            let head = rest.split('(').next().unwrap_or_default();
            // The call arguments are scanned too: `@final(final := wrapper)`
            // rebinds the name on its own decorator line.
            head.split('.').next() == Some(name) && !contains_word(&rest[head.len()..], name)
        } else {
            false
        };
        if !allowed && contains_word(scanned, name) {
            return true;
        }
    }
    false
}

fn contains_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(start, _)| {
        let before = line[..start].chars().next_back();
        let after = line[start + word.len()..].chars().next();
        let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// A top-level def decorated as a fixture of any shape. `collect_fixture_defs`
/// records only plain fixtures, so a renamed one
/// (`@pytest.fixture(name="tmp_path")`) would otherwise leave a conftest
/// looking fixture-free while it overrides a built-in fixture.
fn declares_renamed_or_any_fixture(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| {
        let decorators = match statement {
            Stmt::FunctionDef(function) => &function.decorator_list,
            Stmt::AsyncFunctionDef(function) => &function.decorator_list,
            _ => return false,
        };
        super::owners_tests::decorator_names(decorators)
            .iter()
            .any(|name| name.ends_with("fixture"))
    })
}
