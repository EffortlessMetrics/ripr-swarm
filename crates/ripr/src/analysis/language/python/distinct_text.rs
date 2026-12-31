//! A changed fixed text that one test requires (#21345, #21431).
//!
//! `return "is a Python keyword"` can lie several calls below the function a
//! test uses, too far for the call reading. The text itself shows where the
//! value came from: when it stands on the changed line and nowhere else a
//! value could be built from, a passing check that needs the text
//! ([`required_side`]) ran that line, and fails once the text is gone. No call is evaluated.
//!
//! The reading holds only for a changed `return` or `raise` line, or for a
//! `message = "..."` line whose very next statement returns or raises that
//! name, and only while every other source of the text is ruled out:
//!
//! * the text is one run of at least three words, without `{`, `}` or `%`,
//!   and is not a message the interpreter raises itself;
//! * no other string of the workspace holds it, or holds a run of two or
//!   more of its words that a template could complete. Test functions are
//!   left out of that search, since no other test reads their locals;
//! * inside the crediting test the text stands only on the expected side of
//!   the comparison, or in the literal `parametrize` cells of one argument
//!   that the body names only there;
//! * the comparison is a plain statement of the test body with no `return`,
//!   `raise` or skip before it, in a test with no other decorators;
//! * the line is not in a `__post_init__`: whether a generated constructor
//!   runs it is the question of the constructor reading.

use super::bool_oracle::count_bindings;
use super::expr_full_name;
use super::module_constants::assigned_attribute_names;
use super::source_facts::parse_module_result;
use super::static_limits::test_has_mocked_module;
use super::{PythonAssertion, PythonTest};
use crate::analysis::diff::ripr_artifact_roots;
use crate::analysis::seam_cache::cache_base_dir;
use rustpython_parser::ast::{self, CmpOp, Constant, Expr, Mod, Ranged, Stmt};
use rustpython_parser::{Mode, StringKind, Tok, lexer::lex};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Fewer words than this can stand in a program for many reasons.
const MIN_WORDS: usize = 3;

/// Runs of words that CPython's own errors, `argparse` and click use. A test
/// can see such a text without the project's line.
const INTERPRETER_TEXTS: [&str; 48] = [
    "Expecting value",
    "Expecting property name",
    "Extra data",
    "Invalid control character",
    "index out of range",
    "from an empty",
    "from empty",
    "not in list",
    "does not match",
    "not supported between",
    "object is not",
    "object has no",
    "has no attribute",
    "unexpected keyword argument",
    "positional argument",
    "takes no arguments",
    "invalid literal for",
    "could not convert",
    "division by zero",
    "values to unpack",
    "is not defined",
    "changed size during",
    "changed during iteration",
    "No such file",
    "No module named",
    "must be str",
    "must be real number",
    "out of range",
    "arguments are required",
    "unrecognized arguments",
    "invalid choice",
    "expected one argument",
    "expected at least one",
    "expected at most one",
    "not allowed with argument",
    "ambiguous option",
    "this help message",
    "No such option",
    "No such command",
    "Missing argument",
    "Missing option",
    "unexpected extra argument",
    "for help.",
    "Permission denied",
    "Is a directory",
    "Not a directory",
    "File exists",
    "Operation not permitted",
];

/// Names that stop a test at run time, or run it another way.
const STOPPING_NAMES: [&str; 9] = [
    "pytest_pyfunc_call",
    "pytest_runtest_call",
    "pytest_runtest_protocol",
    "skip",
    "skipTest",
    "SkipTest",
    "xfail",
    "importorskip",
    "exit",
];

/// Names that hand a test its own arguments, or compare equal to anything.
const REFUSED_TEST_NAMES: [&str; 10] = [
    "locals",
    "vars",
    "eval",
    "exec",
    "request",
    "inspect",
    "fail",
    "ANY",
    "__contains__",
    "__eq__",
];

/// Names that read a file. A test that asks a document for the text
/// (`"..." in README.read_text()`) runs no changed line.
const FILE_READS: [&str; 4] = ["open", "read_bytes", "read_text", "readlines"];

/// Whether the test, or a name of its file or a `conftest.py` that it uses (a
/// fixture, a helper, a module value), reads a file itself.
fn test_reads_a_file(
    file: &Path,
    source: &str,
    function: &Function<'_>,
    module: &[Stmt],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let words = |text: &str| -> BTreeSet<String> {
        text.split(|letter: char| !letter.is_alphanumeric() && letter != '_')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let reads = |text: &str| {
        FILE_READS.iter().any(|name| text.contains(name)) && {
            let named = words(text);
            FILE_READS.iter().any(|name| named.contains(*name))
        }
    };
    let Some(own) = source.get(function.span()) else {
        return true;
    };
    if reads(own) {
        return true;
    }
    let used = words(own);
    let supplies = |source: &str, body: &[Stmt]| {
        body.iter().any(|statement| {
            let names: Vec<&str> = match statement {
                Stmt::FunctionDef(def) => vec![def.name.as_str()],
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .filter_map(|target| match target {
                        Expr::Name(name) => Some(name.id.as_str()),
                        _ => None,
                    })
                    .collect(),
                Stmt::AnnAssign(assign) => match assign.target.as_ref() {
                    Expr::Name(name) => vec![name.id.as_str()],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            names.iter().any(|name| used.contains(*name))
                && source
                    .get(usize::from(statement.start())..usize::from(statement.end()))
                    .is_none_or(reads)
        })
    };
    supplies(source, module)
        || sources.iter().any(|(other, source)| {
            other != file
                && other.file_name().is_some_and(|name| name == "conftest.py")
                && FILE_READS.iter().any(|name| source.contains(name))
                && match parse_module_result(other, source) {
                    Ok(Mod::Module(conftest)) => supplies(source, &conftest.body),
                    _ => true,
                }
        })
}

/// Whether `source` can tell a mock what `==` or `in` answers. Reading the
/// method of a class (`C.__eq__.__code__`) tells nothing.
fn tells_a_mock_to_compare(source: &str) -> bool {
    let mocks = source.contains("mock") || source.contains("Mock");
    ["__contains__", "__eq__"].iter().any(|method| {
        source.match_indices(method).any(|(at, _)| {
            let rest = &source[at + method.len()..];
            rest.starts_with(".return_value")
                || rest.starts_with(".side_effect")
                || (mocks
                    && (rest.starts_with(['"', '\''])
                        || rest
                            .trim_start()
                            .strip_prefix('=')
                            .is_some_and(|value| !value.starts_with('='))))
        })
    })
}

/// Attributes that hold the text a program wrote: of `capsys`, `caplog`,
/// `subprocess` and the runners of click, typer and tox.
const OUTPUT_NAMES: [&str; 6] = ["out", "err", "output", "stdout", "stderr", "text"];

/// One string token of a file.
struct Literal {
    range: Range<usize>,
    line: usize,
    /// The value between the quotes; an f-string keeps its `{...}` fields.
    value: String,
    /// The value of the whole run of adjacent strings this one belongs to,
    /// and where that run starts.
    joined: Rc<str>,
    run_start: usize,
    formatted: bool,
    /// The source spells an escape, so the line does not show the text.
    escaped: bool,
    /// The whole statement is this string: a docstring, never a value a
    /// template completes.
    docstring: bool,
    /// The statement that holds the string starts with `return` or `raise`, or
    /// sets a name that the next statement returns or raises.
    leaves_function: bool,
}

/// What the reading needs of one file.
struct FileText {
    literals: Vec<Literal>,
    /// Where the file names a runtime skip.
    stops: Vec<usize>,
}

/// The strings of each file read once per run.
#[derive(Default)]
pub(super) struct FileLiterals {
    by_file: RefCell<HashMap<PathBuf, Option<Rc<FileText>>>>,
}

impl Literal {
    fn holds(&self, text: &str) -> bool {
        self.joined.contains(text)
    }

    /// Whether a fixed part of two or more words is a piece of `text`, so a
    /// template or a concatenation could build the text from it.
    fn completes(&self, text: &str) -> bool {
        !self.docstring
            && template_runs(&self.value)
                .iter()
                .any(|run| run_builds(run, text))
    }
}

impl FileLiterals {
    fn of(&self, file: &Path, source: &str) -> Option<Rc<FileText>> {
        if let Some(known) = self.by_file.borrow().get(file) {
            return known.clone();
        }
        let read = literals(source).map(Rc::new);
        self.by_file
            .borrow_mut()
            .insert(file.to_path_buf(), read.clone());
        read
    }
}

/// The edit whose text is read.
pub(super) struct TextEdit<'a> {
    pub(super) file: &'a Path,
    pub(super) line: usize,
    pub(super) new_line: &'a str,
    pub(super) old_line: Option<&'a str>,
    /// Every line the whole diff removes.
    pub(super) removed_lines: &'a [&'a str],
}

/// The comparison that pins the changed text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DistinctTextUse {
    pub(super) test_file: PathBuf,
    pub(super) test_line: usize,
    pub(super) assertion_line: usize,
    pub(super) old: String,
    pub(super) new: String,
    /// The test's file imports from the package of the changed file, so the
    /// tests of that file run this project even when no call path is found:
    /// a command line test calls no function by name.
    pub(super) imports_package: bool,
    /// The run of words the check requires.
    pub(super) text: String,
}

impl DistinctTextUse {
    /// The assertion of `test` this use names.
    pub(super) fn assertion<'t>(&self, test: &'t PythonTest) -> Option<&'t PythonAssertion> {
        if test.file != self.test_file || test.line != self.test_line {
            return None;
        }
        let mut found = test
            .assertions
            .iter()
            .filter(|assertion| assertion.line == self.assertion_line);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }
}

/// The test comparison that notices the changed text, or None when any other
/// source of the text cannot be ruled out.
pub(super) fn distinct_text_use(
    edit: &TextEdit<'_>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    memo: &FileLiterals,
) -> Option<DistinctTextUse> {
    let source = sources.get(edit.file)?;
    // Most changed lines hold no quote or do not leave their function.
    if !edit.new_line.contains(['"', '\'']) {
        return None;
    }
    let own = memo.of(edit.file, source)?;
    // The changed string, when the line holds exactly one distinctive text.
    let mut on_line = own
        .literals
        .iter()
        .filter(|literal| literal.line == edit.line && literal.leaves_function)
        .filter(|literal| !literal.value.contains('\n'))
        .filter_map(|literal| Some((literal, distinct_run(literal)?)));
    let changed = on_line.next();
    if on_line.next().is_some() {
        return None;
    }
    let leaves = own
        .literals
        .iter()
        .any(|literal| literal.line == edit.line && literal.leaves_function);
    if !leaves {
        return None;
    }
    let new_text = changed.as_ref().map(|(_, text)| text.clone());
    let old_text = edit.old_line.and_then(|old| {
        let mut found = line_literals(old)
            .iter()
            .filter_map(distinct_run)
            .collect::<Vec<_>>();
        (found.len() == 1).then(|| found.pop()).flatten()
    });
    let new_after = new_text.filter(|text| {
        // The old side must not hold the text in any form.
        let plain = letters(text);
        !edit
            .removed_lines
            .iter()
            .any(|removed| removed.contains(text.as_str()) || letters(removed).contains(&plain))
    });
    let old_before = old_text.filter(|text| {
        !letters(edit.new_line).contains(&letters(text))
            && edit
                .removed_lines
                .iter()
                .filter(|removed| removed.contains(text.as_str()))
                .count()
                == 1
    });
    [(new_after, true), (old_before, false)]
        .into_iter()
        .filter_map(|(text, is_new)| Some((text?, is_new)))
        .find_map(|(text, is_new)| {
            let used = pinned_in(&text, sources, tests, memo)?;
            let own_literal = changed
                .as_ref()
                .filter(|_| is_new)
                .map(|(literal, _)| literal.run_start);
            stands_alone(&text, edit.file, own_literal, sources, tests, memo).then(|| {
                let shown = |line: Option<&str>| line.unwrap_or("(absent)").trim().to_string();
                let imports_package = tests
                    .iter()
                    .filter(|test| test.file == used.test_file && test.line == used.test_line)
                    .any(|test| imports_package_of(test, edit.file));
                DistinctTextUse {
                    old: shown(edit.old_line),
                    new: shown(Some(edit.new_line)),
                    imports_package,
                    ..used
                }
            })
        })
}

/// How many entries, and how many bytes of one file, the searches below read:
/// first the folders of the test and the module, then the whole project.
const DATA_ENTRIES: usize = 5_000;
const PROJECT_ENTRIES: usize = 50_000;
const DATA_BYTES: u64 = 2_000_000;

/// The kinds of file a program reads texts from, anywhere in the project.
const DATA_KINDS: [&str; 19] = [
    "cfg",
    "conf",
    "csv",
    "html",
    "ini",
    "j2",
    "jinja",
    "jinja2",
    "json",
    "jsonl",
    "mo",
    "po",
    "properties",
    "tmpl",
    "toml",
    "txt",
    "xml",
    "yaml",
    "yml",
];

/// Folders of the project that hold prose, builds or installed packages.
const NO_DATA_FOLDERS: [&str; 8] = [
    "build",
    "dist",
    "doc",
    "docs",
    "node_modules",
    "site-packages",
    "target",
    "venv",
];

/// Whether a file that is not Python holds the text: any file beside the test
/// or beside the changed module, and a data file or template elsewhere in the
/// project. A message catalog, a template or recorded output can print it
/// without the changed line. A folder too large to search counts as one that
/// holds it. Prose, such as `docs` or a `README.md`, is not searched, and
/// neither is what ripr wrote or other copies of the source: a report, the diff
/// itself, coverage's pages.
pub(super) fn stands_in_data_file(root: &Path, file: &Path, used: &DistinctTextUse) -> bool {
    stands_beside_cache(root, &cache_base_dir(root), file, used)
}

pub(super) fn stands_beside_cache(
    root: &Path,
    cache: &Path,
    file: &Path,
    used: &DistinctTextUse,
) -> bool {
    let own: Vec<PathBuf> = ripr_artifact_roots(root, cache, None)
        .into_iter()
        .map(|folder| root.join(folder))
        .collect();
    let beside = [file, used.test_file.as_path()]
        .into_iter()
        .filter_map(Path::parent)
        .map(|folder| root.join(folder))
        .collect();
    let search = Search {
        root,
        own: &own,
        text: &used.text,
    };
    search.finds_text(beside, DATA_ENTRIES, false)
        || search.finds_text(vec![root.to_path_buf()], PROJECT_ENTRIES, true)
}

struct Search<'s> {
    root: &'s Path,
    /// Folders ripr writes.
    own: &'s [PathBuf],
    text: &'s str,
}

impl Search<'_> {
    fn finds_text(&self, mut open: Vec<PathBuf>, mut left: usize, whole_project: bool) -> bool {
        let text = self.text;
        while let Some(folder) = open.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                return true;
            };
            // Beside a module at the top of the project stand its build folders.
            let skips_folders = whole_project || folder == self.root;
            for entry in entries {
                let Ok((kind, entry)) = entry.and_then(|entry| Ok((entry.file_type()?, entry)))
                else {
                    return true;
                };
                let Some(rest) = left.checked_sub(1) else {
                    return true;
                };
                left = rest;
                let path = entry.path();
                let name = entry.file_name();
                if kind.is_dir() {
                    let name = name.to_string_lossy();
                    // The bytecode cache repeats the module itself.
                    let skipped = name == "__pycache__"
                        || name.starts_with('.')
                        || (skips_folders && NO_DATA_FOLDERS.contains(&name.as_ref()))
                        || self.own.contains(&path)
                        // Coverage's pages of the source, and an environment
                        // of any name.
                        || name == "htmlcov"
                        || path.join("pyvenv.cfg").is_file();
                    if !skipped {
                        open.push(path);
                    }
                    continue;
                }
                let end = path
                    .extension()
                    .map(|end| end.to_string_lossy().to_ascii_lowercase());
                let searched = match end.as_deref() {
                    Some("py" | "pyc") => false,
                    // The change itself, saved for `--diff`. A patch further
                    // down can be the input of a test.
                    Some("diff" | "patch") if folder == self.root => false,
                    Some(end) if whole_project => DATA_KINDS.contains(&end),
                    None => !whole_project,
                    Some(_) => true,
                };
                if !searched {
                    continue;
                }
                let small = std::fs::metadata(&path).is_ok_and(|data| data.len() <= DATA_BYTES);
                let free_of_text = small
                    && std::fs::read(&path).is_ok_and(|bytes| {
                        !holds(&bytes, text.as_bytes()) || is_ripr_report(&bytes)
                    });
                if !free_of_text {
                    return true;
                }
            }
        }
        false
    }
}

fn holds(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

/// Whether a file is a saved report of ripr, as text or in JSON. It repeats the
/// changed line.
fn is_ripr_report(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ripr static RIPR exposure analysis")
        || holds(bytes, b"\"canonical_gap_id\"")
}

/// Whether the test's file imports a module of the top package that holds
/// `file`, by an absolute name (`from tox.report import HandledError` for
/// `src/tox/config/main.py`).
fn imports_package_of(test: &PythonTest, file: &Path) -> bool {
    let package = file
        .parent()
        .into_iter()
        .flat_map(Path::iter)
        .filter_map(|part| part.to_str())
        .find(|part| !matches!(*part, "src" | "lib" | "python"));
    package.is_some_and(|package| {
        test.imports.iter().any(|import| {
            let module = if import.source_module.is_empty() {
                &import.imported
            } else {
                &import.source_module
            };
            module.split('.').next() == Some(package)
        })
    })
}

/// The longest run of a literal outside its template fields, when it is
/// distinctive enough to identify the line.
fn distinct_run(literal: &Literal) -> Option<String> {
    if literal.escaped || literal.value.contains(['%', '$']) {
        return None;
    }
    let run = template_runs(&literal.value)
        .into_iter()
        .max_by_key(|run| run.split_whitespace().count())?;
    (run.split_whitespace().count() >= MIN_WORDS
        && !INTERPRETER_TEXTS.iter().any(|known| run.contains(known)))
    .then(|| run.to_string())
}

/// The fixed parts of a text that may be a template: between `{...}` fields,
/// `%` conversions and `$name` placeholders.
fn template_runs(value: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    for (index, part) in value.split('%').enumerate() {
        // `%-5.2f` and `%(name)s` end at the conversion letter.
        let part = if index == 0 {
            part
        } else {
            let after_key = part
                .strip_prefix('(')
                .and_then(|rest| rest.split_once(')'))
                .map_or(part, |(_, rest)| rest);
            after_key
                .find(|character: char| character.is_ascii_alphabetic())
                .and_then(|letter| after_key.get(letter + 1..))
                .unwrap_or_default()
        };
        for part in part.split(['{', '}']) {
            for (index, part) in part.split('$').enumerate() {
                let name = |character: char| character.is_alphanumeric() || character == '_';
                let fixed = if index == 0 {
                    part
                } else {
                    part.trim_start_matches(name)
                };
                runs.push(fixed.trim());
            }
        }
    }
    runs.retain(|run| !run.is_empty());
    runs
}

/// Whether two or more words of `run` are a part of `text` that another
/// string could complete: the run lies in the text, ends with the text's
/// start or starts with its end.
fn run_builds(run: &str, text: &str) -> bool {
    let words: Vec<&str> = run.split_whitespace().collect();
    if words.len() < 2 {
        return false;
    }
    if text.contains(run) {
        return true;
    }
    let of_text: Vec<&str> = text.split_whitespace().collect();
    (2..=words.len().min(of_text.len())).any(|count| {
        words.ends_with(of_text.get(..count).unwrap_or_default())
            || words.starts_with(of_text.get(of_text.len() - count..).unwrap_or_default())
    })
}

fn letters(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The string tokens of a file, or None when it does not lex.
fn literals(source: &str) -> Option<FileText> {
    let mut found: Vec<Literal> = Vec::new();
    let mut stops = Vec::new();
    let mut line = 1;
    let mut counted = 0;
    let mut depth = 0_usize;
    let mut starts_statement = true;
    let mut leaves_function = false;
    let mut assigned = AssignedText::default();
    // Strings that so far are the whole statement.
    let mut whole_statement: Vec<usize> = Vec::new();
    let mut run: Option<usize> = None;
    for token in lex(source, Mode::Module) {
        let (token, range) = token.ok()?;
        if !matches!(token, Tok::String { .. }) {
            join_run(&mut found, &mut run);
        }
        assigned.read(&token, starts_statement, &mut found);
        match &token {
            Tok::Newline => {
                for index in whole_statement.drain(..) {
                    found[index].docstring = true;
                }
                starts_statement = true;
                continue;
            }
            Tok::Indent | Tok::Dedent | Tok::EndOfFile => {
                starts_statement = true;
                whole_statement.clear();
                continue;
            }
            Tok::Semi => {
                starts_statement = true;
                whole_statement.clear();
                continue;
            }
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth = depth.saturating_sub(1),
            Tok::Name { name } if STOPPING_NAMES.contains(&name.as_str()) => {
                stops.push(usize::from(range.start()));
            }
            _ => {}
        }
        if starts_statement {
            leaves_function = matches!(token, Tok::Return | Tok::Raise);
        }
        if let Tok::String { value, kind, .. } = &token {
            let start = usize::from(range.start());
            line += source.get(counted..start)?.matches('\n').count();
            counted = start;
            if starts_statement || !whole_statement.is_empty() {
                whole_statement.push(found.len());
            }
            let first = *run.get_or_insert(found.len());
            let run_start = found.get(first).map_or(start, |head| head.range.start);
            found.push(Literal {
                range: start..usize::from(range.end()),
                line,
                joined: Rc::from(decoded(value).as_str()),
                value: decoded(value),
                escaped: value.contains('\\'),
                run_start,
                formatted: matches!(kind, StringKind::FString | StringKind::RawFString),
                docstring: false,
                leaves_function,
            });
        } else {
            whole_statement.clear();
        }
        // `if x: return "..."` starts a statement after its header's colon.
        starts_statement = depth == 0 && matches!(token, Tok::Colon);
    }
    join_run(&mut found, &mut run);
    Some(FileText {
        literals: found,
        stops,
    })
}

/// Follows `message = "..."` into the statement right below it, which hands
/// the text out when it is a `return` or `raise` that reads the name.
#[derive(Default)]
struct AssignedText {
    /// The first name of the running statement, and where its strings start.
    target: Option<(String, usize)>,
    /// The running statement is `target = ...`.
    assigns: bool,
    /// The name the statement above set, with its strings.
    above: Option<(String, Range<usize>)>,
    tokens: usize,
}

impl AssignedText {
    fn read(&mut self, token: &Tok, starts_statement: bool, found: &mut [Literal]) {
        match token {
            Tok::Newline => {
                self.above = self
                    .target
                    .take()
                    .filter(|_| self.assigns)
                    .map(|(name, start)| (name, start..found.len()));
                return;
            }
            Tok::Indent | Tok::Dedent | Tok::Semi | Tok::Colon => {
                self.above = None;
                self.target = None;
                return;
            }
            _ => {}
        }
        if starts_statement {
            self.tokens = 0;
            self.assigns = false;
            self.target = match token {
                Tok::Name { name } => Some((name.clone(), found.len())),
                _ => None,
            };
            if !matches!(token, Tok::Return | Tok::Raise) {
                self.above = None;
            }
        }
        self.tokens += 1;
        if self.tokens == 2 {
            self.assigns = matches!(token, Tok::Equal);
        }
        if let Tok::Name { name } = token
            && self.above.as_ref().is_some_and(|(set, _)| set == name)
            && let Some((_, strings)) = self.above.take()
        {
            for literal in found.get_mut(strings).into_iter().flatten() {
                literal.leaves_function = true;
            }
        }
    }
}

/// Gives each string of the run that starts at `run` the text of the whole
/// run, and ends the run.
fn join_run(found: &mut [Literal], run: &mut Option<usize>) {
    let Some(members) = run.take().and_then(|first| found.get_mut(first..)) else {
        return;
    };
    if members.len() < 2 {
        return;
    }
    let joined: Rc<str> = members
        .iter()
        .map(|member| member.value.as_str())
        .collect::<String>()
        .into();
    for member in members {
        member.joined = Rc::clone(&joined);
    }
}

/// The text of a string token with its numeric escapes read and every other
/// escape as a space. A raw string is read the same way, which can only find
/// more text in it.
fn decoded(value: &str) -> String {
    if !value.contains('\\') {
        return value.to_string();
    }
    let mut parts = value.split('\\');
    let mut text = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let digits = match part.chars().next() {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => 0,
        };
        let read = part
            .get(1..=digits)
            .filter(|_| digits > 0)
            .and_then(|code| u32::from_str_radix(code, 16).ok())
            .and_then(char::from_u32);
        if let Some(character) = read {
            text.push(character);
            text.push_str(part.get(1 + digits..).unwrap_or_default());
        } else {
            text.push(' ');
            text.push_str(part.get(1..).unwrap_or_default());
        }
    }
    text
}

/// The string tokens of one line, which may open or close a bracket.
fn line_literals(line: &str) -> Vec<Literal> {
    lex(line.trim(), Mode::Module)
        .map_while(Result::ok)
        .filter_map(|(token, range)| match token {
            Tok::String { value, kind, .. } => Some(Literal {
                range: usize::from(range.start())..usize::from(range.end()),
                line: 1,
                joined: Rc::from(value.as_str()),
                run_start: usize::from(range.start()),
                escaped: value.contains('\\'),
                value,
                formatted: matches!(kind, StringKind::FString | StringKind::RawFString),
                docstring: false,
                leaves_function: false,
            }),
            _ => None,
        })
        .collect()
}

/// Whether no string of the workspace but the changed one can supply `text`.
fn stands_alone(
    text: &str,
    changed_file: &Path,
    changed_start: Option<usize>,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    memo: &FileLiterals,
) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    let pairs: Vec<String> = words.windows(2).map(|pair| pair.join(" ")).collect();
    let plain: Vec<char> = letters(text).chars().collect();
    sources.iter().all(|(file, source)| {
        let spans = std::cell::OnceCell::new();
        let in_test = |offset: usize| {
            spans
                .get_or_init(|| test_function_spans(file, source, tests))
                .iter()
                .any(|span: &Range<usize>| span.contains(&offset))
        };
        // The same letters anywhere else, as a name, a comment, a list of
        // words or in another case, could be turned into the text.
        let own = (file == changed_file).then_some(changed_start).flatten();
        if spelled_outside(&plain, source, own.is_some(), &in_test) {
            return false;
        }
        // A file that writes no two words of the text side by side holds
        // neither the text nor a run a template could complete.
        if !pairs.iter().any(|pair| source.contains(pair.as_str())) {
            return true;
        }
        let Some(read) = memo.of(file, source) else {
            return false;
        };
        read.literals.iter().all(|literal| {
            if file == changed_file && changed_start == Some(literal.run_start) {
                return true;
            }
            if !literal.holds(text) && !literal.completes(text) {
                return true;
            }
            // No other test reads a test's own strings; the crediting test is
            // read on its own.
            in_test(literal.range.start)
        })
    })
}

/// Whether `source` spells `plain` more often than its own changed string
/// does, outside the test functions. Reads the file once without copying it
/// (Knuth-Morris-Pratt over its letters).
fn spelled_outside(
    plain: &[char],
    source: &str,
    own: bool,
    in_test: &impl Fn(usize) -> bool,
) -> bool {
    let at = |index: usize| plain.get(index).copied();
    // The longest proper prefix that also ends at each place of `plain`.
    let mut restart = vec![0_usize; plain.len()];
    let back = |restart: &[usize], matched: usize| {
        restart
            .get(matched.saturating_sub(1))
            .copied()
            .unwrap_or_default()
    };
    let mut matched = 0;
    for (index, character) in plain.iter().copied().enumerate().skip(1) {
        while matched > 0 && at(matched) != Some(character) {
            matched = back(&restart, matched);
        }
        matched += usize::from(at(matched) == Some(character));
        if let Some(slot) = restart.get_mut(index) {
            *slot = matched;
        }
    }
    let mut found = 0;
    matched = 0;
    for (offset, character) in source.char_indices() {
        if !character.is_alphanumeric() {
            continue;
        }
        for lower in character.to_lowercase() {
            while matched > 0 && at(matched) != Some(lower) {
                matched = back(&restart, matched);
            }
            matched += usize::from(at(matched) == Some(lower));
            if matched == plain.len() {
                found += usize::from(!in_test(offset));
                matched = back(&restart, matched);
            }
        }
    }
    found > usize::from(own)
}

/// The spans of the collected test functions of one file, decorators included.
fn test_function_spans(file: &Path, source: &str, tests: &[PythonTest]) -> Vec<Range<usize>> {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return Vec::new();
    };
    functions(&module.body)
        .filter(|function| {
            tests
                .iter()
                .any(|test| test.file == file && test.name == function.name)
        })
        .map(|function| function.span())
        .collect()
}

/// A module-level function or a method of a module-level class.
struct Function<'a> {
    name: &'a str,
    arguments: &'a ast::Arguments,
    body: &'a [Stmt],
    decorators: &'a [Expr],
    class_decorators: &'a [Expr],
    /// A method of a class whose only base is `unittest.TestCase`.
    stock_case: bool,
    /// The file the function stands in.
    module: &'a [Stmt],
    range: Range<usize>,
}

impl Function<'_> {
    fn span(&self) -> Range<usize> {
        let start = self
            .decorators
            .first()
            .map_or(self.range.start, |first| usize::from(first.start()));
        start.min(self.range.start)..self.range.end
    }
}

fn functions(body: &[Stmt]) -> impl Iterator<Item = Function<'_>> {
    fn of<'a>(
        statement: &'a Stmt,
        class_decorators: &'a [Expr],
        stock_case: bool,
        module: &'a [Stmt],
    ) -> Option<Function<'a>> {
        let range = usize::from(statement.start())..usize::from(statement.end());
        match statement {
            Stmt::FunctionDef(function) => Some(Function {
                name: function.name.as_str(),
                arguments: &function.args,
                body: &function.body,
                decorators: &function.decorator_list,
                class_decorators,
                stock_case,
                module,
                range,
            }),
            Stmt::AsyncFunctionDef(function) => Some(Function {
                name: function.name.as_str(),
                arguments: &function.args,
                body: &function.body,
                decorators: &function.decorator_list,
                class_decorators,
                stock_case,
                module,
                range,
            }),
            _ => None,
        }
    }
    body.iter().flat_map(move |statement| {
        let methods: Vec<Function<'_>> = match statement {
            Stmt::ClassDef(class) => {
                let stock_case = is_stock_case(class, body);
                class
                    .body
                    .iter()
                    .filter_map(|member| of(member, &class.decorator_list, stock_case, body))
                    .collect()
            }
            other => of(other, &[], false, body).into_iter().collect(),
        };
        methods
    })
}

/// The first test that compares a value it did not write with `text`.
fn pinned_in(
    text: &str,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    memo: &FileLiterals,
) -> Option<DistinctTextUse> {
    tests.iter().find_map(|test| {
        if !test.activation_controls.is_empty() || test.collected_from.is_some() {
            return None;
        }
        let source = sources.get(&test.file)?;
        if !source.contains(text) || source.contains("pytestmark") {
            return None;
        }
        let Ok(Mod::Module(module)) = parse_module_result(&test.file, source) else {
            return None;
        };
        let mut named = functions(&module.body).filter(|function| {
            function.name == test.name
                && (line_of(source, function.span().start)..=line_of(source, function.range.end))
                    .contains(&test.line)
        });
        let function = named.next()?;
        if named.next().is_some() {
            return None;
        }
        if test_reads_a_file(&test.file, source, &function, &module.body, sources) {
            return None;
        }
        let read = memo.of(&test.file, source)?;
        if !runs_to_the_end(&test.file, source, &function, &read, sources, tests, memo) {
            return None;
        }
        // A mock told what to answer (`fake.out.__contains__.return_value = True`)
        // answers for any text.
        if sources
            .iter()
            .any(|(_, source)| tells_a_mock_to_compare(source))
        {
            return None;
        }
        // `str(...)` cannot answer `==` for itself; another value can when
        // some class of the workspace defines the comparison, and so can a
        // mock.
        let text_only = test_has_mocked_module(test)
            || test.constant_rebinding.fixture_substitution
            || sources.iter().any(|(_, source)| {
                source.contains("def __eq__") || source.contains("def __contains__")
            });
        let assertion_line = pinning_assertion(text, source, &function, &read.literals, text_only)?;
        test.assertions
            .iter()
            .any(|assertion| assertion.line == assertion_line)
            .then(|| DistinctTextUse {
                test_file: test.file.clone(),
                test_line: test.line,
                assertion_line,
                old: String::new(),
                new: String::new(),
                imports_package: false,
                text: text.to_string(),
            })
    })
}

/// Whether no skip a fixture, hook or helper calls can end the test early:
/// neither its own file, outside the other tests, nor a `conftest.py` names
/// one.
fn runs_to_the_end(
    file: &Path,
    source: &str,
    function: &Function<'_>,
    read: &FileText,
    sources: &HashMap<PathBuf, String>,
    tests: &[PythonTest],
    memo: &FileLiterals,
) -> bool {
    let own = function.span();
    let spans = if read.stops.is_empty() {
        Vec::new()
    } else {
        test_function_spans(file, source, tests)
    };
    read.stops
        .iter()
        .all(|stop| !own.contains(stop) && spans.iter().any(|span| span.contains(stop)))
        && sources.iter().all(|(other, source)| {
            other.file_name().is_none_or(|name| name != "conftest.py")
                || memo
                    .of(other, source)
                    .is_some_and(|read| read.stops.is_empty())
        })
}

fn line_of(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map_or(0, |before| before.matches('\n').count() + 1)
}

fn is_stock_case(class: &ast::StmtClassDef, module: &[Stmt]) -> bool {
    matches!(class.bases.as_slice(), [base]
    if expr_full_name(base).is_some_and(|name| {
        matches!(name.as_str(), "unittest.TestCase" | "TestCase") && keeps_import(module, &name)
    })) && class.keywords.is_empty()
}

/// Whether `spelling` still means what the library it names defines: the
/// file binds its first name once, by the plain import, and replaces no
/// attribute of its last name.
fn keeps_import(module: &[Stmt], spelling: &str) -> bool {
    let (root, last) = match spelling.split_once('.') {
        Some((root, last)) => (root, last),
        None => (spelling, spelling),
    };
    let home = match last {
        "TestCase" => "unittest",
        "escape" => "re",
        _ => "pytest",
    };
    let plain = |alias: &ast::Alias| alias.asname.is_none() && alias.name.as_str() == root;
    let imported = module.iter().any(|statement| match statement {
        Stmt::Import(import) => root == home && import.names.iter().any(plain),
        Stmt::ImportFrom(import) => {
            root == last
                && import
                    .module
                    .as_ref()
                    .is_some_and(|from| from.as_str() == home)
                && import.level.is_none_or(|level| level.to_usize() == 0)
                && import.names.iter().any(plain)
        }
        _ => false,
    });
    imported
        && count_bindings(module, root) == 1
        && !assigned_attribute_names(module)
            .iter()
            .any(|name| name == last || name == "*")
}

/// The side of a plain test statement that must hold the whole text for the
/// statement to pass: `==` and `in`, the pattern of an exception check, and
/// their `unittest` spellings.
fn required_side<'a>(
    statement: &'a Stmt,
    text: &str,
    name: Option<&str>,
    function: &Function<'_>,
    text_only: bool,
) -> Option<&'a Expr> {
    // `str(...)` cannot answer a comparison for itself, nor can the output of
    // a run (`capsys.readouterr().out`, `result.stderr`).
    let readable = |read: &Expr| {
        !text_only
            || match read {
                Expr::Call(call) => {
                    matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "str")
                }
                Expr::Attribute(attribute) => OUTPUT_NAMES.contains(&attribute.attr.as_str()),
                _ => false,
            }
    };
    let equal = |left: &'a Expr, right: &'a Expr| {
        let (side, read) = match (holds_text(left, text, name), holds_text(right, text, name)) {
            (true, false) => (left, right),
            (false, true) => (right, left),
            _ => return None,
        };
        readable(read).then_some(side)
    };
    let member = |part: &'a Expr, whole: &'a Expr| {
        let spelled = matches!(part, Expr::Constant(_) | Expr::JoinedStr(_) | Expr::Name(_));
        (spelled
            && holds_text(part, text, name)
            && !holds_text(whole, text, name)
            && readable(whole))
        .then_some(part)
    };
    let method = |expr: &'a Expr| -> Option<(&'a str, &'a ast::ExprCall)> {
        let Expr::Call(call) = expr else {
            return None;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return None;
        };
        (function.stock_case
            && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self"))
        .then_some((attribute.attr.as_str(), call))
    };
    match statement {
        Stmt::Assert(assertion) => {
            let Expr::Compare(compare) = assertion.test.as_ref() else {
                return None;
            };
            match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                ([CmpOp::Eq], [right]) => equal(&compare.left, right),
                ([CmpOp::In], [right]) => member(&compare.left, right),
                _ => None,
            }
        }
        Stmt::Expr(statement) => match method(&statement.value)? {
            ("assertEqual", call) => equal(call.args.first()?, call.args.get(1)?),
            ("assertIn", call) => member(call.args.first()?, call.args.get(1)?),
            _ => None,
        },
        Stmt::With(with) => {
            // An outer manager could swallow the failed check.
            let [item] = with.items.as_slice() else {
                return None;
            };
            let Expr::Call(call) = &item.context_expr else {
                return None;
            };
            let pattern = match method(&item.context_expr) {
                Some(("assertRaisesRegex", call)) => call.args.get(1)?,
                Some(_) => return None,
                None if expr_full_name(call.func.as_ref()).is_some_and(|name| {
                    matches!(name.as_str(), "pytest.raises" | "raises")
                        && keeps_import(function.module, &name)
                }) =>
                {
                    &call
                        .keywords
                        .iter()
                        .find(|keyword| {
                            keyword
                                .arg
                                .as_ref()
                                .is_some_and(|arg| arg.as_str() == "match")
                        })?
                        .value
                }
                None => return None,
            };
            required_pattern(pattern, text, name, function.module).then_some(pattern)
        }
        _ => None,
    }
}

/// Whether a pattern matches only what holds the text: written plainly, or
/// passed whole through `re.escape`.
fn required_pattern(pattern: &Expr, text: &str, name: Option<&str>, module: &[Stmt]) -> bool {
    if let Expr::Call(call) = pattern {
        return expr_full_name(call.func.as_ref()).as_deref() == Some("re.escape")
            && keeps_import(module, "re.escape")
            && call.keywords.is_empty()
            && matches!(call.args.as_slice(), [only]
                if !matches!(only, Expr::Tuple(_) | Expr::List(_) | Expr::Dict(_))
                    && holds_text(only, text, name));
    }
    // A choice, an optional part, a class or a flag could match without it.
    constant_text(pattern).is_some_and(|written| {
        written.contains(text) && !written.contains(['|', '?', '*', '{', '['])
    })
}

/// The line of the comparison in `function` that holds only while the
/// project supplies `text`.
fn pinning_assertion(
    text: &str,
    source: &str,
    function: &Function<'_>,
    literals: &[Literal],
    text_only: bool,
) -> Option<usize> {
    if !function.class_decorators.is_empty() {
        return None;
    }
    let argument = text_argument(text, function)?;
    let span = function.span();
    let held: Vec<&Literal> = literals
        .iter()
        .filter(|literal| {
            span.contains(&literal.range.start) && (literal.holds(text) || literal.completes(text))
        })
        .collect();
    let body_start = usize::from(function.body.first()?.start());
    if held
        .iter()
        .filter(|literal| literal.range.start < body_start)
        .count()
        != argument.as_ref().map_or(0, |argument| argument.cells)
    {
        return None;
    }
    let name = argument.as_ref().map(|argument| argument.name.as_str());
    let mut expected: Vec<Range<usize>> = Vec::new();
    let mut lines = Vec::new();
    for statement in function.body {
        let Some(side) = required_side(statement, text, name, function, text_only) else {
            continue;
        };
        expected.push(usize::from(side.start())..usize::from(side.end()));
        lines.push(usize::from(statement.start()));
    }
    let first = *lines.first()?;
    let in_expected = |offset: usize| expected.iter().any(|side| side.contains(&offset));
    if held
        .iter()
        .any(|literal| literal.range.start >= body_start && !in_expected(literal.range.start))
    {
        return None;
    }
    // The test's other strings, put together, must not spell the text either.
    let supplied: String = literals
        .iter()
        .filter(|literal| {
            span.contains(&literal.range.start)
                && !literal.docstring
                && !in_expected(literal.range.start)
                && (literal.range.start >= body_start || !literal.holds(text))
        })
        .map(|literal| letters(&literal.value))
        .collect();
    if supplied.contains(&letters(text)) {
        return None;
    }
    if let Some(name) = name
        && literals.iter().any(|literal| {
            literal.formatted
                && (body_start..span.end).contains(&literal.range.start)
                && literal.value.contains(name)
                && !in_expected(literal.range.start)
        })
    {
        return None;
    }
    for token in lex(source, Mode::Module) {
        let (token, range) = token.ok()?;
        let offset = usize::from(range.start());
        if offset < body_start {
            continue;
        }
        if offset >= span.end {
            break;
        }
        match token {
            Tok::Return | Tok::Raise | Tok::Yield if offset < first => return None,
            Tok::Name { name: read }
                if REFUSED_TEST_NAMES.contains(&read.as_str())
                    || (name == Some(read.as_str()) && !in_expected(offset)) =>
            {
                return None;
            }
            _ => {}
        }
    }
    Some(line_of(source, first))
}

struct TextArgument {
    name: String,
    /// How many of its cells hold the text.
    cells: usize,
}

/// The `parametrize` argument whose cells hold the text: `Some(None)` when no
/// decorator holds it, None when the decorators are not read.
#[allow(
    clippy::option_option,
    reason = "an unreadable decorator differs from an unused one"
)]
fn text_argument(text: &str, function: &Function<'_>) -> Option<Option<TextArgument>> {
    let mut found: Option<TextArgument> = None;
    for decorator in function.decorators {
        let Expr::Call(call) = decorator else {
            return None;
        };
        if expr_full_name(call.func.as_ref()).as_deref() != Some("pytest.mark.parametrize")
            || call.keywords.iter().any(|keyword| {
                keyword
                    .arg
                    .as_ref()
                    .is_none_or(|name| name.as_str() != "ids")
            })
        {
            return None;
        }
        let [names, rows] = call.args.as_slice() else {
            return None;
        };
        let names = argument_names(names)?;
        let rows = elements(rows)?;
        if rows.is_empty() {
            return None;
        }
        for row in rows {
            let cells: Vec<&Expr> = if names.len() == 1 {
                vec![row]
            } else {
                elements(row)?.iter().collect()
            };
            if cells.len() != names.len() {
                return None;
            }
            for (name, cell) in names.iter().zip(cells) {
                if !holds_text(cell, text, None) {
                    continue;
                }
                match &mut found {
                    Some(argument) if argument.name == *name => argument.cells += 1,
                    Some(_) => return None,
                    None => {
                        found = Some(TextArgument {
                            name: name.clone(),
                            cells: 1,
                        });
                    }
                }
            }
        }
    }
    if found.is_some() {
        // A fixture can ask for the argument by its name.
        let parameters = function.arguments;
        let supplied: Vec<String> = function
            .decorators
            .iter()
            .filter_map(|decorator| match decorator {
                Expr::Call(call) => argument_names(call.args.first()?),
                _ => None,
            })
            .flatten()
            .collect();
        if !parameters.posonlyargs.is_empty()
            || !parameters.kwonlyargs.is_empty()
            || parameters.vararg.is_some()
            || parameters.kwarg.is_some()
            || parameters.args.iter().any(|parameter| {
                let name = parameter.def.arg.as_str();
                name != "self" && !supplied.iter().any(|known| known == name)
            })
        {
            return None;
        }
    }
    Some(found)
}

fn argument_names(names: &Expr) -> Option<Vec<String>> {
    if let Some(text) = constant_text(names) {
        let names: Vec<String> = text
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        return (!names.is_empty()).then_some(names);
    }
    elements(names)?
        .iter()
        .map(|name| constant_text(name).map(str::to_string))
        .collect()
}

fn elements(expr: &Expr) -> Option<&[Expr]> {
    match expr {
        Expr::Tuple(tuple) => Some(&tuple.elts),
        Expr::List(list) => Some(&list.elts),
        _ => None,
    }
}

fn constant_text(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a display spells `text`, or shows the argument `name`, where an
/// exact comparison needs it.
fn holds_text(expr: &Expr, text: &str, name: Option<&str>) -> bool {
    match expr {
        Expr::Constant(_) => constant_text(expr).is_some_and(|value| value.contains(text)),
        Expr::Name(read) => name == Some(read.id.as_str()),
        Expr::JoinedStr(joined) => joined.values.iter().any(|part| match part {
            Expr::FormattedValue(field) => {
                field.format_spec.is_none()
                    && matches!(field.value.as_ref(), Expr::Name(read) if name == Some(read.id.as_str()))
            }
            other => constant_text(other).is_some_and(|value| value.contains(text)),
        }),
        Expr::Tuple(tuple) => tuple.elts.iter().any(|part| holds_text(part, text, name)),
        Expr::List(list) => list.elts.iter().any(|part| holds_text(part, text, name)),
        Expr::Dict(dict) => dict.values.iter().any(|part| holds_text(part, text, name)),
        _ => false,
    }
}
