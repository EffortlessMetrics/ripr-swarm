//! Doctest examples pytest collects, read as the tests they are
//! (RIPR-SPEC-0238 rule 26, #9619).
//!
//! With `--doctest-modules` in the pytest configuration, the `>>>` examples in
//! a module's function docstrings are tests: `slugify("Hello World")` followed
//! by `'hello-world'` fails when the function returns anything else. A module
//! whose only oracle is such an example has no test file for the relation
//! index to read, so its changed lines read `no_static_path`.
//!
//! This pass turns an example into the assertion it states and hands it to the
//! existing test extraction, so owner identity, shadowing, module-mock and
//! oracle-strength gates apply to it exactly as to a hand-written test:
//!
//! ```text
//! >>> slugify("Hello World")      assert slugify("Hello World") == 'hello-world'
//! 'hello-world'
//! ```
//!
//! An exact-value oracle alone does not say the example notices the edit
//! (`truncate("abc", 5)` returns `'abc'` with or without an off-by-one cut), so
//! an example is kept only when running it distinguishes the old function from
//! the new one ([`super::doctest_eval`]). An example the evaluator cannot run
//! still calls the owner and compares its output, so it is kept as an opaque
//! comparison: it reaches the owner, earns no credit and asks for no repair
//! (#13869). An example is read at all only when it is certain to be that
//! assertion:
//!
//! - the docstring belongs to a top-level `def` (a decorated one is never
//!   evaluated, only kept as an opaque comparison) and every example
//!   in it is one `>>>` line, a call of a bare name with literal arguments,
//!   followed by one expected line equal to the `repr` of a string, integer or
//!   boolean. Any other example (a statement, a continuation, a trace, `...`,
//!   `<BLANKLINE>`) may change the namespace the later examples run in, so the
//!   docstring is not read at all;
//! - no `# doctest:` directive and no backslash appears in the docstring, so
//!   the text pytest matches is the text read here;
//! - the example exists unchanged in the old source (the diff does not write
//!   its own oracle), and the module is changed by the diff;
//! - pytest collects the module's doctests ([`collects_doctests`]).
//!
//! The synthesized test carries a path no file has, so nothing reads it from
//! disk and no rule that treats the owner's own file as an edited test applies
//! to it.

use super::PythonTest;
use super::approx_band::parse_expression;
use super::doctest_eval::{Function, Value, literal};
use super::module_constants::mentions_identifier;
use super::source_facts::{extract_source_facts, parse_module_result};
use super::source_utils::SourceText;
use crate::analysis::committed_source::{committed_text_at, exists_at};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::path::{Component, Path, PathBuf};

mod elsewhere;
mod glob;
pub(super) use elsewhere::{
    examples_run_elsewhere_limit, is_examples_run_elsewhere_limit, mark_examples_run_elsewhere,
};
pub(super) use glob::GlobDoctests;
pub(crate) use glob::PythonDoctestInputs;

/// The unknown custom helper an undecided example's comparison is written as.
pub(super) const OPAQUE_DOCTEST_HELPER: &str = "assert_doctest_output_matches(";

/// The most examples read from one module, so a generated file of thousands of
/// docstrings cannot dominate the run.
const MAX_EXAMPLES_PER_MODULE: usize = 64;

/// The most bytes read from one configuration file or `conftest.py`.
const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// The tests the doctest examples of changed module `file` state: examples of
/// the new source that also stand in the old source, that pytest collects and
/// whose result differs between the old and the new function (an exact
/// assertion), or that the evaluator cannot run (an opaque comparison).
pub(super) fn doctest_tests(
    file: &Path,
    new_source: &str,
    old_source: &str,
    root: &Path,
) -> Vec<PythonTest> {
    if !collects_doctests(root, file) {
        return Vec::new();
    }
    let (Ok(Mod::Module(new_module)), Ok(Mod::Module(old_module))) = (
        parse_module_result(file, new_source),
        parse_module_result(file, old_source),
    ) else {
        return Vec::new();
    };
    let Some(import_module) = dotted_module_path(file) else {
        return Vec::new();
    };
    let new_text = SourceText::new(new_source);
    let old_text = SourceText::new(old_source);
    // The evaluator reads `len` as the builtin; a module that binds the name
    // may run something else.
    if binds_len(&new_module.body, new_source) || binds_len(&old_module.body, old_source) {
        return Vec::new();
    }
    let new_names = defined_names(&new_module.body, new_source);
    let old_names = defined_names(&old_module.body, old_source);
    let mut tests = Vec::new();
    let mut count = 0usize;
    for statement in &new_module.body {
        let Stmt::FunctionDef(function) = statement else {
            continue;
        };
        let name = function.name.as_str();
        if !new_names.iter().any(|defined| defined == name)
            || !old_names.iter().any(|defined| defined == name)
        {
            continue;
        }
        let Some(old_function) = old_module.body.iter().find_map(|old| match old {
            Stmt::FunctionDef(candidate) if candidate.name.as_str() == name => Some(candidate),
            _ => None,
        }) else {
            continue;
        };
        let Some(new_examples) = examples_of(function, &new_text, new_source) else {
            continue;
        };
        let old_examples = examples_of(old_function, &old_text, old_source).unwrap_or_default();
        // A body the evaluator cannot run leaves every example undecided.
        let bodies = Function::of(function).zip(Function::of(old_function));
        for example in new_examples {
            // The example must have been there before the diff.
            if !old_examples
                .iter()
                .any(|old| old.call == example.call && old.expected == example.expected)
            {
                continue;
            }
            count += 1;
            if count > MAX_EXAMPLES_PER_MODULE {
                return tests;
            }
            if !example.calls(name) {
                continue;
            }
            let decided = bodies.as_ref().and_then(|(new_body, old_body)| {
                example_notices_edit(&example, old_body, new_body, name)
            });
            let test = match decided {
                Some(true) => example_test(file, &import_module, name, &example),
                Some(false) => None,
                // A collected example the evaluator cannot run still calls the
                // owner and compares its output; reading nothing would claim
                // no test path (#13869). It stays an opaque comparison.
                None => undecided_example_test(file, &import_module, name, &example),
            };
            tests.extend(test);
        }
    }
    tests
}

/// Whether the example, run against the old and the new function, passes on
/// the old and fails on the new; `None` when the evaluator cannot run it.
fn example_notices_edit(
    example: &Example,
    old_function: &Function<'_>,
    new_function: &Function<'_>,
    name: &str,
) -> Option<bool> {
    let arguments = example.arguments(name)?;
    let expected = example.expected_value()?;
    let before = old_function.call(&arguments)?;
    let after = new_function.call(&arguments)?;
    Some(before == expected && after != expected)
}

/// Whether pytest collects the doctests of `file` (RIPR-SPEC-0238 rule 26).
///
/// Only the configuration pytest itself reads is consulted, in pytest's
/// precedence: `pytest.ini`, then `pyproject.toml`'s `[tool.pytest.ini_options]`,
/// then `tox.ini`'s `[pytest]`, then `setup.cfg`'s `[tool:pytest]`. The
/// command line is not known, so collection means "a bare `pytest` run": the
/// configuration must carry `--doctest-modules` in `addopts`, and nothing in it
/// or in a `conftest.py` above the file may select, skip or reshape what is
/// collected. Anything unreadable, oversized or unrecognized is "not collected".
pub(super) fn collects_doctests(root: &Path, file: &Path) -> bool {
    let name = file.file_name().and_then(|name| name.to_str());
    if matches!(name, Some("setup.py" | "__main__.py"))
        || file.extension().is_none_or(|e| e != "py")
    {
        return false;
    }
    // pytest skips these directories while recursing, so a module under one is
    // not collected from a bare run.
    if file.components().any(|component| match component {
        Component::Normal(part) => part.to_str().is_none_or(|part| {
            part.starts_with('.')
                || part.ends_with(".egg")
                || matches!(
                    part,
                    "_darcs" | "build" | "CVS" | "dist" | "node_modules" | "venv" | "{arch}"
                )
        }),
        _ => true,
    }) {
        return false;
    }
    let Some(section) = pytest_section(root) else {
        return false;
    };
    if !section.collects(file) {
        return false;
    }
    conftests_allow_collection(root, file)
}

/// The pytest options of a configuration file, as raw tokens.
struct PytestSection {
    addopts: Vec<String>,
    testpaths: Option<Vec<String>>,
    /// Any option that selects, skips or reshapes collection or doctest
    /// matching, or that this reader does not model.
    reshapes: bool,
}

impl PytestSection {
    fn collects(&self, file: &Path) -> bool {
        self.addopts
            .iter()
            .any(|token| token == "--doctest-modules")
            && !self.refuses("")
            && self.under_testpaths(file)
    }

    /// The `--doctest-glob` patterns of `addopts`, when a bare `pytest` run
    /// collects the text files they match (#17649): nothing else in the
    /// section selects, skips or reshapes collection.
    fn doctest_globs(&self) -> Vec<String> {
        if self.refuses("--doctest-glob") {
            return Vec::new();
        }
        let mut globs = Vec::new();
        let mut tokens = self.addopts.iter();
        while let Some(token) = tokens.next() {
            if token == "--doctest-glob" {
                match tokens.next() {
                    Some(value) => globs.push(value.clone()),
                    None => return Vec::new(),
                }
            } else if let Some(value) = token.strip_prefix("--doctest-glob=") {
                globs.push(value.to_string());
            }
        }
        globs
    }

    /// Whether an option selects, skips or reshapes what a bare run collects.
    /// `allowed` names the one refused flag the caller reads itself.
    fn refuses(&self, allowed: &str) -> bool {
        const REFUSED_FLAGS: [&str; 18] = [
            "--ignore",
            "--ignore-glob",
            "--deselect",
            "-k",
            "-m",
            "--doctest-glob",
            "--doctest-ignore-import-errors",
            "--pyargs",
            "--collect-only",
            "--co",
            "--confcutdir",
            "--rootdir",
            "--import-mode",
            "--override-ini",
            "-o",
            "-c",
            "--config-file",
            "-p",
        ];
        // A positional token names a collection target, so a bare `pytest` run
        // collects that target and not the whole tree. The value of an allowed
        // flag given as a separate token is not a target.
        let mut previous_allowed = false;
        let positional = self.addopts.iter().any(|token| {
            let value_of_allowed = previous_allowed;
            previous_allowed = !allowed.is_empty() && token == allowed;
            !token.starts_with('-') && !value_of_allowed
        });
        self.reshapes
            || positional
            || self.addopts.iter().any(|token| {
                ["-k", "-m", "-o", "-c", "-p"]
                    .iter()
                    .any(|short| token.starts_with(short) && !token.starts_with("--"))
                    || matches!(
                        token.as_str(),
                        "--lf"
                            | "--ff"
                            | "--sw"
                            | "--nf"
                            | "--last-failed"
                            | "--failed-first"
                            | "--stepwise"
                            | "--new-first"
                    )
            })
            || self.addopts.iter().any(|token| {
                REFUSED_FLAGS
                    .iter()
                    .filter(|flag| **flag != allowed)
                    .any(|flag| {
                        token == flag
                            || token
                                .strip_prefix(flag)
                                .is_some_and(|rest| rest.starts_with('='))
                    })
                    || token.contains("no:doctest")
            })
    }

    fn under_testpaths(&self, file: &Path) -> bool {
        match &self.testpaths {
            None => true,
            Some(paths) => {
                !paths.is_empty()
                    && paths.iter().any(|path| {
                        let path = Path::new(path.trim_start_matches("./"));
                        file.starts_with(path)
                    })
            }
        }
    }
}

fn read_bounded(path: &Path) -> Option<String> {
    use std::io::Read;
    if let Some(committed) = committed_text_at(path, MAX_CONFIG_BYTES) {
        return committed.ok();
    }
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_CONFIG_BYTES {
        return None;
    }
    // One byte past the limit: a file that grew after the check is refused,
    // never read as a truncated configuration that hides a later flag.
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_CONFIG_BYTES).then_some(text)
}

/// The first configuration file pytest would use, as a section.
fn pytest_section(root: &Path) -> Option<PytestSection> {
    // Newer pytest reads these before the files modeled below; their options
    // are not modeled, so their presence leaves collection unknown.
    if [".pytest.ini", "pytest.toml", ".pytest.toml"]
        .iter()
        .any(|name| exists_at(&root.join(name)))
    {
        return None;
    }
    if exists_at(&root.join("pytest.ini")) {
        return section_of(&read_bounded(&root.join("pytest.ini"))?, "[pytest]", false);
    }
    if let Some(text) = read_bounded(&root.join("pyproject.toml"))
        && text
            .lines()
            .any(|line| line.trim() == "[tool.pytest.ini_options]")
        && !text.lines().any(|line| line.trim() == "[tool.pytest]")
    {
        return section_of(&text, "[tool.pytest.ini_options]", true);
    }
    for (name, header) in [("tox.ini", "[pytest]"), ("setup.cfg", "[tool:pytest]")] {
        if let Some(text) = read_bounded(&root.join(name))
            && text.lines().any(|line| line.trim() == header)
        {
            return section_of(&text, header, false);
        }
    }
    tox_command_section(root)
}

/// The pytest options of a `tox.ini` `[testenv]` `commands` line (#4561), for a
/// project whose only doctest signal is the command it runs
/// (`pytest --doctest-modules`).
///
/// Read only when no pytest configuration of any kind exists: a
/// `pyproject.toml` pytest table, whichever form, may reshape what a bare
/// `pytest` collects (the `humanize` negative twin), so it leaves collection
/// unknown. A line is read only when it is exactly one pytest invocation
/// (`pytest`, `py.test` or `python -m pytest`) with no shell operator, factor
/// condition or `tox` substitution other than an empty `{posargs}`.
fn tox_command_section(root: &Path) -> Option<PytestSection> {
    if read_bounded(&root.join("pyproject.toml")).is_some_and(|text| {
        text.lines()
            .any(|line| line.trim().starts_with("[tool.pytest"))
    }) {
        return None;
    }
    let text = read_bounded(&root.join("tox.ini"))?;
    let mut in_testenv = false;
    let mut in_commands = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && !line.starts_with(char::is_whitespace) {
            in_testenv = trimmed == "[testenv]";
            in_commands = false;
            continue;
        }
        if !in_testenv || trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';')
        {
            continue;
        }
        let command = if line.starts_with(char::is_whitespace) {
            if !in_commands {
                continue;
            }
            trimmed
        } else if let Some((key, value)) = trimmed.split_once('=') {
            in_commands = key.trim() == "commands";
            if !in_commands {
                continue;
            }
            value.trim()
        } else {
            in_commands = false;
            continue;
        };
        if let Some(section) = pytest_command_section(command) {
            return Some(section);
        }
    }
    None
}

/// The options of one command line when it is a single bare pytest run.
fn pytest_command_section(command: &str) -> Option<PytestSection> {
    let command = command.replace("{posargs}", "");
    if command.contains([
        '&', '|', ';', '$', '`', '{', '}', '<', '>', ':', '#', '(', ')',
    ]) {
        return None;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let rest = match words.as_slice() {
        ["pytest" | "py.test", rest @ ..] | ["python" | "python3", "-m", "pytest", rest @ ..] => {
            rest
        }
        _ => return None,
    };
    let addopts: Vec<String> = rest.iter().map(|word| (*word).to_string()).collect();
    addopts
        .iter()
        .any(|word| word == "--doctest-modules")
        .then_some(PytestSection {
            addopts,
            testpaths: None,
            reshapes: false,
        })
}

/// The options of one section. Values may continue on later lines (INI
/// indentation or an open TOML array); every quoted or bare word of the value
/// is a token.
fn section_of(text: &str, header: &str, toml: bool) -> Option<PytestSection> {
    let mut in_section = false;
    let mut depth = 0i32;
    let mut current: Option<String> = None;
    let mut values: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if depth == 0 && trimmed.starts_with('[') && !trimmed.contains('=') {
            in_section = trimmed == header;
            current = None;
            continue;
        }
        if !in_section || trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';')
        {
            continue;
        }
        let continuation = depth > 0 || (!toml && line.starts_with(char::is_whitespace));
        if !continuation {
            let (key, value) = trimmed.split_once('=')?;
            current = Some(key.trim().to_string());
            values.push((key.trim().to_string(), tokens(value)));
        } else if let Some(key) = &current {
            let entry = values.iter_mut().rev().find(|(name, _)| name == key)?;
            entry.1.extend(tokens(trimmed));
        }
        let opens = i32::try_from(trimmed.matches('[').count()).ok()?;
        let closes = i32::try_from(trimmed.matches(']').count()).ok()?;
        depth = (depth + opens - closes).max(0);
        if toml && trimmed.contains("\"\"\"") {
            return None;
        }
    }
    let option = |name: &str| values.iter().find(|(key, _)| key == name);
    let known = [
        "addopts",
        "testpaths",
        "minversion",
        "pythonpath",
        "python_files",
    ];
    let reshapes = values
        .iter()
        .any(|(key, _)| !known.contains(&key.as_str()) && key != "required_plugins")
        || option("python_files").is_some();
    Some(PytestSection {
        addopts: option("addopts").map(|(_, tokens)| tokens.clone())?,
        testpaths: option("testpaths").map(|(_, tokens)| tokens.clone()),
        reshapes,
    })
}

/// The words of one value fragment: quotes, brackets and commas separate.
fn tokens(value: &str) -> Vec<String> {
    value
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '[' | ']' | ','))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Every `conftest.py` from the root down to the file's directory, and the
/// ones directly under the root's subdirectories (a hook there reshapes every
/// collected item), must leave collection and the doctest namespace alone.
/// Substring matches are deliberate: `collect_ignore_glob`, a `doctest_namespace`
/// fixture or any `pytest_*` hook is refused without modeling it.
fn conftests_allow_collection(root: &Path, file: &Path) -> bool {
    // On the module's path a fixture or an ignore list reaches the module's
    // items; a conftest elsewhere reaches them only through a session-wide
    // hook or plugin list (its fixtures and ignore lists stay in its own tree).
    const ON_PATH: [&str; 5] = [
        "doctest",
        "collect_ignore",
        "def pytest_",
        "autouse",
        "pytest_plugins",
    ];
    const ELSEWHERE: [&str; 2] = ["def pytest_", "pytest_plugins"];
    const MAX_SIBLING_DIRECTORIES: usize = 256;
    let clean = |directory: &Path, refused: &[&str]| {
        let conftest = root.join(directory).join("conftest.py");
        !exists_at(&conftest)
            || read_bounded(&conftest)
                .is_some_and(|text| !refused.iter().any(|word| text.contains(word)))
    };
    let mut directory = PathBuf::new();
    if !clean(&directory, &ON_PATH) {
        return false;
    }
    for component in file.parent().into_iter().flat_map(Path::components) {
        directory.push(component);
        if !clean(&directory, &ON_PATH) {
            return false;
        }
    }
    let Ok(entries) = crate::analysis::committed_source::read_dir_at(root) else {
        return true;
    };
    // Directory order is arbitrary, so a cap that stopped early would pick
    // different directories per run: a root with more subdirectories than the
    // cap is unknown and refuses the read.
    let directories: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.path().strip_prefix(root).map(Path::to_path_buf).ok())
        .take(MAX_SIBLING_DIRECTORIES + 1)
        .collect();
    directories.len() <= MAX_SIBLING_DIRECTORIES
        && directories
            .iter()
            .all(|directory| clean(directory, &ELSEWHERE))
}

/// One `>>> call(...)` example and the literal line that follows it.
#[derive(Debug, PartialEq, Eq)]
struct Example {
    /// 1-indexed file line of the `>>>` line.
    line: usize,
    call: String,
    expected: String,
}

impl Example {
    /// Whether the example's call names `name` directly.
    fn calls(&self, name: &str) -> bool {
        matches!(parse_expression(&self.call), Some(Expr::Call(call))
            if matches!(call.func.as_ref(), Expr::Name(callee) if callee.id.as_str() == name))
    }

    /// The literal arguments of `name(...)`, in call order.
    fn arguments(&self, name: &str) -> Option<Vec<Value>> {
        let Expr::Call(call) = parse_expression(&self.call)? else {
            return None;
        };
        let Expr::Name(callee) = call.func.as_ref() else {
            return None;
        };
        if callee.id.as_str() != name || !call.keywords.is_empty() {
            return None;
        }
        call.args.iter().map(literal).collect()
    }

    /// The expected value, only when the line is exactly its `repr`.
    fn expected_value(&self) -> Option<Value> {
        let value = literal(&parse_expression(&self.expected)?)?;
        (value.repr()? == self.expected).then_some(value)
    }
}

/// Every example of a function's docstring, or `None` when the function has no
/// docstring or it holds anything that is not a plain call-and-literal example.
fn examples_of(
    function: &ast::StmtFunctionDef,
    text: &SourceText<'_>,
    source: &str,
) -> Option<Vec<Example>> {
    let Some(Stmt::Expr(expression)) = function.body.first() else {
        return None;
    };
    let Expr::Constant(constant) = expression.value.as_ref() else {
        return None;
    };
    let Constant::Str(value) = &constant.value else {
        return None;
    };
    // An escape in the source (`\n`, `\x0a`, a line continuation) decodes to
    // text whose line count differs from the file's, so the lines read here
    // would not be the file's lines.
    let range = expression.value.range();
    if source
        .get(usize::from(range.start())..usize::from(range.end()))
        .is_none_or(|raw| raw.contains('\\'))
    {
        return None;
    }
    let first_line = text.line_for_offset(usize::from(expression.value.range().start()));
    read_examples(value, first_line)
}

/// The examples of one docstring.
///
/// `first_line` is the file line of the docstring's opening quotes; line `k`
/// of the value is on file line `first_line + k`, which holds while the
/// docstring has no backslash (a continuation or escape would shift it).
fn read_examples(docstring: &str, first_line: usize) -> Option<Vec<Example>> {
    if docstring.contains('\\')
        || docstring.contains("# doctest")
        || docstring.contains("<BLANKLINE>")
    {
        return None;
    }
    let lines: Vec<&str> = docstring.lines().collect();
    let mut examples = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let trimmed = lines[index].trim_start();
        if trimmed.starts_with("...") {
            return None;
        }
        let Some(call) = trimmed.strip_prefix(">>> ") else {
            if trimmed.starts_with(">>>") {
                return None;
            }
            index += 1;
            continue;
        };
        let indent = lines[index].len() - trimmed.len();
        let want = lines.get(index + 1)?;
        let want_trimmed = want.trim_start();
        // The expected output is one non-blank line at the example's indent
        // that is neither a prompt nor a continuation, ended by a blank line,
        // the next prompt or the end of the docstring.
        if want_trimmed.is_empty()
            || want.len() - want_trimmed.len() != indent
            || want_trimmed.starts_with(">>>")
            || want_trimmed.starts_with("...")
        {
            return None;
        }
        if let Some(after) = lines.get(index + 2)
            && !after.trim().is_empty()
            && !after.trim_start().starts_with(">>>")
        {
            return None;
        }
        examples.push(Example {
            line: first_line + index,
            call: call.trim().to_string(),
            expected: want_trimmed.trim_end().to_string(),
        });
        index += 2;
    }
    (!examples.is_empty()).then_some(examples)
}

/// The test the example states, extracted like any other test.
fn example_test(
    file: &Path,
    import_module: &str,
    name: &str,
    example: &Example,
) -> Option<PythonTest> {
    let test_name = format!("test_doctest_line_{}", example.line);
    let synthetic = format!(
        "from {import_module} import {name}\n\n\ndef {test_name}():\n    assert (\n        {}\n    ) == {}\n",
        example.call, example.expected
    );
    synthetic_test(file, example, &synthetic)
}

/// Extract the one test of `synthetic`, placed at the example's line.
fn synthetic_test(file: &Path, example: &Example, synthetic: &str) -> Option<PythonTest> {
    // Extraction admits ordinary test modules. Its input exists only in
    // memory; public test identity belongs to the file containing the prompt.
    let mut tests = extract_source_facts(Path::new("tests/test_doctest.py"), synthetic).tests;
    if tests.len() != 1 {
        return None;
    }
    let mut test = tests.remove(0);
    test.file = file.to_path_buf();
    test.doctest_example = true;
    test.line = example.line;
    for assertion in &mut test.assertions {
        assertion.line = example.line;
    }
    Some(test)
}

/// The test an example states when the evaluator cannot run it: the owner
/// call compared by the doctest runner, which ripr does not evaluate. The
/// comparison is an opaque assertion helper, so the example reaches the owner
/// without an oracle ripr can credit or call weak.
fn undecided_example_test(
    file: &Path,
    import_module: &str,
    name: &str,
    example: &Example,
) -> Option<PythonTest> {
    let test_name = format!("test_doctest_line_{}", example.line);
    let synthetic = format!(
        "from {import_module} import {name}\n\n\ndef {test_name}():\n    assert_doctest_output_matches(\n        {}\n        ,\n        {},\n    )\n",
        example.call,
        // The comparison is opaque, so the expected text is evidence only; a
        // text that cannot be written plainly is named by a placeholder and
        // the example still abstains instead of reading no test path.
        python_string_literal(&example.expected)
            .unwrap_or_else(|| "\"<doctest output>\"".to_string())
    );
    synthetic_test(file, example, &synthetic)
}

/// `text` as a one-line Python string literal: any character but a
/// backslash (the doctest reader admits none), a control character or
/// whitespace other than a plain space, so no escape or line break is
/// written. Anything else is not written.
fn python_string_literal(text: &str) -> Option<String> {
    text.chars()
        .all(|ch| ch == ' ' || !(ch.is_control() || ch.is_whitespace() || ch == '\\'))
        .then(|| format!("\"{}\"", text.replace('"', "\\\"")))
}

/// `idioms/texts.py` as `idioms.texts`, or `None` when a component is not an
/// identifier (a hyphenated directory cannot be imported by name).
fn dotted_module_path(file: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for component in file.with_extension("").components() {
        let text = component.as_os_str().to_str()?;
        if text.is_empty()
            || !text
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            || text.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        {
            return None;
        }
        parts.push(text.to_string());
    }
    if parts.last().map(String::as_str) == Some("__init__") {
        parts.pop();
    }
    (!parts.is_empty()).then(|| parts.join("."))
}

/// Names a top-level `def` or `class` binds exactly once, with no other
/// top-level statement mentioning the name (an assignment, an import or a
/// decorator application could replace the function the docstring describes),
/// and no `__test__` table that changes what doctest collects.
fn defined_names(body: &[Stmt], source: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut other_text = String::new();
    for statement in body {
        match statement {
            Stmt::FunctionDef(function) => names.push(function.name.to_string()),
            Stmt::ClassDef(class) => names.push(class.name.to_string()),
            other => {
                let range = other.range();
                if let Some(text) = source.get(usize::from(range.start())..usize::from(range.end()))
                {
                    other_text.push_str(text);
                    other_text.push('\n');
                }
            }
        }
    }
    if mentions_identifier(&other_text, "__test__") || other_text.contains("import *") {
        return Vec::new();
    }
    names
        .iter()
        .filter(|name| {
            names.iter().filter(|candidate| candidate == name).count() == 1
                && !mentions_identifier(&other_text, name)
        })
        .cloned()
        .collect()
}

/// Whether a top-level statement binds or mentions `len`, which could shadow
/// the builtin the evaluator assumes. A function that uses `len` itself is
/// the common case, so only statements outside function bodies count, plus a
/// `def len`.
fn binds_len(body: &[Stmt], source: &str) -> bool {
    body.iter().any(|statement| match statement {
        Stmt::FunctionDef(function) => function.name.as_str() == "len",
        Stmt::ClassDef(class) => class.name.as_str() == "len",
        other => {
            let range = other.range();
            source
                .get(usize::from(range.start())..usize::from(range.end()))
                .is_none_or(|text| mentions_identifier(text, "len"))
        }
    })
}
