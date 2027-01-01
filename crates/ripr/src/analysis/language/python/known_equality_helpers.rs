//! numpy.testing and assertpy equality helpers read as the equality they run
//! (#10936, RIPR-SPEC-0238 rule 28).
//!
//! `np.testing.assert_array_equal(parse("1"), [2])` and
//! `assert_that(parse("1")).is_equal_to(2)` fail exactly when the two operands
//! differ, like `assert parse("1") == [2]`. Extraction reads any
//! `assert_*`-named call or `assert_that(..)` chain as an unclassified custom
//! helper (rule 3), because it cannot tell whose helper the name is. This pass
//! runs once the test file is known and re-reads a candidate as
//! `assert left == right` when the file's own imports prove the name is
//! numpy's or assertpy's. The reported oracle text stays the user's call.
//!
//! "Proves" is deliberately narrow, because a wrong exact credit hides a
//! missing test. Every one of these must hold, or the call keeps its reading:
//!
//! - the helper is `numpy.testing.assert_array_equal` or
//!   `numpy.testing.assert_equal` (exactly two positional operands, keywords
//!   only `err_msg`, `verbose`, `strict`), or `assertpy.assert_that(A)`
//!   followed by `.is_equal_to(B)` and nothing else;
//! - its head name is bound exactly once in the file, by a top-level
//!   `import` or `from .. import` that resolves it to that library, and no
//!   name after the head is bound anywhere (`np.testing = fake` binds
//!   `testing`);
//! - the head name is otherwise only used as `head.` (a module alias) or
//!   `head(` (an imported callable), so it is never stored or passed along
//!   where a second name could be rebound;
//! - the file does not rebind names dynamically (`globals(`, `vars(`, `exec(`,
//!   `eval(`, `__dict__`, `__code__`, `sys.modules`, `importlib`, `__import__`,
//!   `import *`), and no line that patches, mocks or `setattr`s mentions the
//!   library or the helper;
//! - the call is not under a `with`, `try` or `match`, where it may be
//!   expected to fail (`with pytest.raises(AssertionError)`); extraction
//!   already dropped the candidate there.
//!
//! Tolerance helpers (`assert_allclose`, `assert_almost_equal`,
//! `assert_array_almost_equal`, `assert_array_less`) and every other
//! `assert_*` name are not candidates.

use super::bool_oracle::count_bindings;
use super::source_facts::parse_module_result;
use super::{KnownEqualityLibrary, PythonKnownEqualityHelper, PythonTest};
use crate::domain::{OracleKind, OracleStrength};
use rayon::prelude::*;
use rustpython_parser::ast::{Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Recheck the workspace at projection time. The cached per-file answer only
/// establishes the spelling in the test, which stays the same if a sibling
/// module or a configured package appears later.
pub(super) fn workspace_libraries(
    root: &Path,
) -> impl FnMut(&Path, KnownEqualityLibrary) -> bool + '_ {
    let mut directories = BTreeMap::new();
    move |file, library| {
        let dir = file.parent().unwrap_or(Path::new(""));
        let (numpy, assertpy) = *directories.entry(dir.to_owned()).or_insert_with(|| {
            let Some(roots) = super::collection_config::library_import_roots(root, dir) else {
                return (false, false);
            };
            let external = |name: &str| {
                roots.iter().all(|base| match std::fs::metadata(base) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                    Ok(metadata) if metadata.is_dir() => {
                        let module = PathBuf::from(format!("{name}.py"));
                        !crate::analysis::disk_spelling::is_file_exactly(&base.join(&module))
                            && !crate::analysis::disk_spelling::is_file_exactly(
                                &base.join(module.with_extension("pyc")),
                            )
                            && !super::module_value::initializer_in_package(&base.join(name))
                            && !super::module_value::extension_beside(base, &module)
                    }
                    _ => false,
                })
            };
            (external("numpy"), external("assertpy"))
        });
        match library {
            KnownEqualityLibrary::NumpyTesting => numpy,
            KnownEqualityLibrary::Assertpy => assertpy,
        }
    }
}

/// Re-read every provable numpy.testing / assertpy equality candidate as the
/// comparison it runs.
pub(super) fn credit_known_equality_helpers<'a>(
    tests: &mut [PythonTest],
    read_source: impl Fn(&Path) -> Option<&'a str> + Sync,
    mut external_library: impl FnMut(&Path, KnownEqualityLibrary) -> bool,
) {
    let uses_helper = |test: &PythonTest| {
        test.assertions
            .iter()
            .any(|assertion| assertion.known_equality_helper.is_some())
    };
    // The workspace source-fact parse answers most helpers (#10914); a file
    // is parsed here only for a helper it left unanswered. Debug builds parse
    // every helper file to check the supplied answers.
    let unanswered = |test: &PythonTest| {
        test.assertions.iter().any(|assertion| {
            assertion
                .known_equality_helper
                .as_ref()
                .is_some_and(|helper| cfg!(debug_assertions) || helper.established.is_none())
        })
    };
    // Each file is parsed once; the parses run in parallel (#10914).
    let paths: BTreeSet<&Path> = tests
        .iter()
        .filter(|test| uses_helper(test) && unanswered(test))
        .map(|test| test.file.as_path())
        .collect();
    let token = crate::analysis::cancellation::current_token();
    let files: BTreeMap<PathBuf, (&'a str, Option<Vec<Stmt>>)> = paths
        .into_par_iter()
        .filter_map(|path| {
            let source = read_source(path)?;
            let body = crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                match parse_module_result(path, source) {
                    Ok(Mod::Module(module)) => Some(module.body),
                    _ => None,
                }
            });
            Some((path.to_path_buf(), (source, body)))
        })
        .collect();
    for test in tests.iter_mut() {
        if !uses_helper(test) {
            continue;
        }
        if let Some((source, body)) = files.get(&test.file) {
            prove_known_equality_helpers(source, body.as_deref(), std::slice::from_mut(test));
        }
        for assertion in &mut test.assertions {
            let Some(helper) = &assertion.known_equality_helper else {
                continue;
            };
            if helper.established == Some(true)
                && !broadcasts_a_scalar(helper)
                && external_library(&test.file, helper.library)
            {
                assertion.gate_text = format!("assert {} == {}", helper.left, helper.right);
                assertion.oracle_kind = OracleKind::ExactValue;
                assertion.oracle_strength = OracleStrength::Strong;
                assertion.oracle_shape = super::PythonOracleShape::ExactAssertion;
            }
        }
    }
}

/// Answers `established` on every helper of `tests`, which belong to the file
/// `source` parses to (`body` is None when it does not parse). An answer
/// already present must agree.
pub(super) fn prove_known_equality_helpers(
    source: &str,
    body: Option<&[Stmt]>,
    tests: &mut [PythonTest],
) {
    let mut helpers = tests
        .iter_mut()
        .flat_map(|test| test.assertions.iter_mut())
        .filter_map(|assertion| assertion.known_equality_helper.as_mut())
        .peekable();
    if helpers.peek().is_none() {
        return;
    }
    let imports = body.and_then(|body| FileImports::read(source, body));
    for helper in helpers {
        let established = imports
            .as_ref()
            .is_some_and(|imports| imports.proves(helper));
        debug_assert!(
            helper
                .established
                .is_none_or(|supplied| supplied == established),
            "supplied known-equality proof differs from the source's for {}",
            helper.callee
        );
        helper.established = Some(established);
    }
}

/// `assert_array_equal(f(), 3)` and `assert_equal(f(), 3)` broadcast a scalar,
/// so they pass for `[3]` as well as `3`; a shape change would go unnoticed
/// and the call is not the `==` it would be elsewhere. assertpy compares
/// with `==` and is not affected.
fn broadcasts_a_scalar(helper: &PythonKnownEqualityHelper) -> bool {
    helper.library == KnownEqualityLibrary::NumpyTesting
        && (scalar_literal(&helper.left) || scalar_literal(&helper.right))
}

fn scalar_literal(operand: &str) -> bool {
    // Unary signs and parentheses nest in any order (`-(0x2)`, `(-0x2)`), so strip them together.
    let text = operand
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '+' | '~' | '(' | ')'));
    matches!(text, "True" | "False" | "None")
        || prefixed_integer(text)
        || text.replace('_', "").parse::<f64>().is_ok()
        || text.ends_with(['j', 'J'])
            && text[..text.len() - 1]
                .replace('_', "")
                .parse::<f64>()
                .is_ok()
        || string_literals_only(text)
}

/// One or more adjacent string literals, which numpy reads as a 0-d scalar.
/// Covers `r`/`b`/`u`/`f` prefixes, triple quotes and implicit concatenation.
fn string_literals_only(text: &str) -> bool {
    let mut rest = text.trim_start();
    let mut seen = false;
    while !rest.is_empty() {
        let body = rest.trim_start_matches(|c: char| {
            matches!(c, 'r' | 'R' | 'b' | 'B' | 'u' | 'U' | 'f' | 'F')
        });
        if rest.len() - body.len() > 2 {
            return false;
        }
        let Some(quote) = body.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            return false;
        };
        let triple: String = std::iter::repeat_n(quote, 3).collect();
        let (open, end) = if body.starts_with(&triple) {
            (3, triple.as_str())
        } else {
            (1, &body[..1])
        };
        let mut idx = open;
        let bytes = body.as_bytes();
        let close = loop {
            if idx >= body.len() {
                return false;
            }
            if bytes[idx] == b'\\' {
                idx += 2;
                continue;
            }
            if body.get(idx..).is_some_and(|tail| tail.starts_with(end)) {
                break idx;
            }
            idx += 1;
        };
        seen = true;
        rest = body[close + end.len()..].trim_start();
    }
    seen
}

/// `0x2`, `0b1` and `0o7` of any width, which `f64` parsing does not read.
fn prefixed_integer(text: &str) -> bool {
    let digits = text.replace('_', "").to_ascii_lowercase();
    [("0x", 16), ("0b", 2), ("0o", 8)]
        .iter()
        .any(|(prefix, radix)| {
            digits
                .strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|ch| ch.is_digit(*radix)))
        })
}

/// One test file's top-level imports and the checks that keep them trusted.
struct FileImports<'a> {
    source: &'a str,
    body: &'a [Stmt],
    /// Bound name to the dotted object its top-level import brings in.
    bound: BTreeMap<String, String>,
}

impl<'a> FileImports<'a> {
    fn read(source: &'a str, body: &'a [Stmt]) -> Option<Self> {
        if writes_names_dynamically(source) {
            return None;
        }
        let mut bound: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut record = |name: String, target: String| {
            // A second top-level import of the same name is ambiguous.
            bound
                .entry(name)
                .and_modify(|existing| *existing = None)
                .or_insert(Some(target));
        };
        for stmt in body {
            match stmt {
                Stmt::Import(import) => {
                    for alias in &import.names {
                        let full = alias.name.as_str();
                        match &alias.asname {
                            Some(asname) => record(asname.to_string(), full.to_string()),
                            None => {
                                let head = full.split('.').next().unwrap_or(full);
                                record(head.to_string(), head.to_string());
                            }
                        }
                    }
                }
                Stmt::ImportFrom(import) => {
                    // Relative imports and star imports name nothing we trust.
                    if import.level.is_some_and(|level| level.to_u32() > 0) {
                        continue;
                    }
                    let Some(module_name) = &import.module else {
                        continue;
                    };
                    for alias in &import.names {
                        if alias.name.as_str() == "*" {
                            continue;
                        }
                        let name = alias.asname.as_ref().unwrap_or(&alias.name);
                        record(
                            name.to_string(),
                            format!("{}.{}", module_name.as_str(), alias.name.as_str()),
                        );
                    }
                }
                _ => {}
            }
        }
        Some(Self {
            source,
            body,
            bound: bound
                .into_iter()
                .filter_map(|(name, target)| Some((name, target?)))
                .collect(),
        })
    }

    /// Whether the helper's callee resolves to the library function its
    /// shape names, with nothing in the file able to rebind it.
    fn proves(&self, helper: &PythonKnownEqualityHelper) -> bool {
        let mut segments = helper.callee.split('.');
        let Some(head) = segments.next() else {
            return false;
        };
        let rest: Vec<&str> = segments.collect();
        let Some(target) = self.bound.get(head) else {
            return false;
        };
        let resolved = std::iter::once(target.as_str())
            .chain(rest.iter().copied())
            .collect::<Vec<_>>()
            .join(".");
        let expected: &[&str] = match helper.library {
            KnownEqualityLibrary::NumpyTesting => &[
                "numpy.testing.assert_array_equal",
                "numpy.testing.assert_equal",
            ],
            KnownEqualityLibrary::Assertpy => &["assertpy.assert_that"],
        };
        if !expected.contains(&resolved.as_str()) {
            return false;
        }
        // The head is bound once, by its import. Names after it are reached
        // as attributes; any binding of one (`np.testing = fake`) rebinds.
        if count_bindings(self.body, head) != 1
            || rest
                .iter()
                .any(|segment| count_bindings(self.body, segment) != 0)
        {
            return false;
        }
        let method = helper.library == KnownEqualityLibrary::Assertpy;
        if method && count_bindings(self.body, "is_equal_to") != 0 {
            return false;
        }
        let callable_import = rest.is_empty();
        if !head_used_only_as_written(self.source, head, callable_import) {
            return false;
        }
        // `np.testing` must itself only be dotted into, never stored.
        if !rest.is_empty()
            && rest.len() > 1
            && !prefix_used_only_dotted(self.source, head, rest[0])
        {
            return false;
        }
        !patches_the_helper(self.source, head, &rest, helper.library)
    }
}

/// Markers of rebinding the AST does not show. A hit anywhere in the file
/// refuses it (the common `monkeypatch.setenv` is not among them).
fn writes_names_dynamically(source: &str) -> bool {
    // Whitespace before the call parenthesis (`exec ("...")`) is still a call, so these
    // names refuse the file wherever they appear as a word.
    const DYNAMIC_NAMES: [&str; 6] = ["globals", "locals", "vars", "exec", "eval", "__import__"];
    if source
        .lines()
        .any(|line| DYNAMIC_NAMES.iter().any(|name| mentions_word(line, name)))
    {
        return true;
    }
    let compact: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
    [
        "__dict__",
        "__code__",
        "sys.modules",
        "importlib",
        "import*",
    ]
    .iter()
    .any(|needle| compact.contains(needle))
}

fn is_word(ch: Option<char>) -> bool {
    ch.is_some_and(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
}

fn import_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("import ") || trimmed.starts_with("from ")
}

/// Every whole-word use of `head` outside the import statements is followed by
/// `.` (a module alias) or by `(` (an imported callable), never stored,
/// returned or passed along.
fn head_used_only_as_written(source: &str, head: &str, callable: bool) -> bool {
    let wanted = if callable { '(' } else { '.' };
    source
        .lines()
        .filter(|line| !import_line(line))
        .all(|line| {
            line.match_indices(head).all(|(at, _)| {
                if is_word(line[..at].chars().next_back())
                    || is_word(line[at + head.len()..].chars().next())
                {
                    return true;
                }
                // `obj.head` is an attribute of something else, not the name.
                if line[..at].trim_end().ends_with('.') {
                    return true;
                }
                line[at + head.len()..].trim_start().starts_with(wanted)
            })
        })
}

/// `head.next` (`np.testing`) is only ever dotted into further.
fn prefix_used_only_dotted(source: &str, head: &str, next: &str) -> bool {
    source
        .lines()
        .filter(|line| !import_line(line))
        .all(|line| {
            let mut rest = line;
            while let Some(at) = rest.find(head) {
                let after = &rest[at + head.len()..];
                let before_word = is_word(rest[..at].chars().next_back());
                rest = after;
                if before_word {
                    continue;
                }
                let Some(tail) = after.trim_start().strip_prefix('.') else {
                    continue;
                };
                let tail = tail.trim_start();
                if let Some(more) = tail.strip_prefix(next)
                    && !is_word(more.chars().next())
                    && !more.trim_start().starts_with('.')
                {
                    return false;
                }
            }
            true
        })
}

/// A line that patches, mocks or `setattr`s and mentions the library or the
/// helper may swap it out.
fn patches_the_helper(
    source: &str,
    head: &str,
    rest: &[&str],
    library: KnownEqualityLibrary,
) -> bool {
    let mut sensitive: Vec<&str> = vec![head];
    sensitive.extend(rest.iter().copied());
    match library {
        KnownEqualityLibrary::NumpyTesting => {
            sensitive.extend(["numpy", "testing", "assert_array_equal", "assert_equal"]);
        }
        KnownEqualityLibrary::Assertpy => {
            sensitive.extend(["assertpy", "assert_that", "is_equal_to"]);
        }
    }
    let has_marker = |line: &str| {
        ["patch", "mock", "Mock", "setattr"]
            .iter()
            .any(|marker| line.contains(marker))
    };
    if source
        .lines()
        .any(|line| has_marker(line) && sensitive.iter().any(|word| mentions_word(line, word)))
    {
        return true;
    }
    // A patch call split across lines puts its target (`"numpy.testing.assert_array_equal"`)
    // on a line of its own, so a library word inside a string literal anywhere in a file
    // that patches or mocks at all refuses it.
    source.lines().any(has_marker)
        && source
            .lines()
            .filter(|line| !import_line(line))
            .any(|line| library_word_in_string(line, library))
}

fn library_word_in_string(line: &str, library: KnownEqualityLibrary) -> bool {
    let words: &[&str] = match library {
        KnownEqualityLibrary::NumpyTesting => {
            &["numpy", "testing", "assert_array_equal", "assert_equal"]
        }
        KnownEqualityLibrary::Assertpy => &["assertpy", "assert_that", "is_equal_to"],
    };
    words.iter().any(|word| {
        line.match_indices(word).any(|(at, _)| {
            let before = &line[..at];
            before.matches('\"').count() % 2 == 1 || before.matches('\'').count() % 2 == 1
        })
    })
}

fn mentions_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(at, _)| {
        !is_word(line[..at].chars().next_back()) && !is_word(line[at + word.len()..].chars().next())
    })
}
