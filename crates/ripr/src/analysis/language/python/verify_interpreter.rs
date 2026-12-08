//! Producer-owned interpreter and confidence for the pytest verify route
//! (#13801, follow-up to #13617).
//!
//! The classifier spells every generated pytest command with PATH `python`.
//! Before findings leave the Python producer, this pass decides once, from
//! static facts at the selected root, which interpreter the printed command
//! names and how confident the route is. Every surface (human, JSON, SARIF,
//! the Python repair card, pilot, MCP) then reads the same evidence lines, so
//! no renderer has to look at the filesystem.
//!
//! - A project `.venv/bin/python` or `venv/bin/python` (POSIX only) replaces
//!   `python`, root-relative, because that is the interpreter the project's
//!   pytest lives in.
//! - When that venv statically lacks pytest, or its layout cannot be read
//!   statically, the route confidence drops below `high`.
//! - With no project venv nothing changes: the command keeps PATH `python` at
//!   its existing confidence. A static producer cannot know whether system
//!   Python has pytest, and a probe would make reports host-dependent;
//!   `ripr doctor` checks the PATH interpreter instead.
//!
//! - A test file under a nested Python project (a directory below the root
//!   that owns the test file and statically declares a project: `setup.py`,
//!   or a `pyproject.toml` / `setup.cfg` with a packaging section, #15302) is
//!   verified from that directory (POSIX only; Windows keeps the root route):
//!   the command carries the test path and the venv interpreter
//!   relative to it, and `suggested_verify_cwd: <dir>` names the directory
//!   relative to the root. Run from the root, pytest cannot import the
//!   project's own package. A root-level project carries no cwd line.
//!
//! - A `src/`-layout project (#15619) imports its package by its bare name
//!   only when it is installed or put on the import path. When the test (or
//!   a `conftest.py` pytest loads for it) may need that bare import (it is
//!   not shown otherwise, #17314) and neither is statically established, a
//!   pytest route
//!   drops from `high` to `medium`: run from the project directory, pytest
//!   fails with `found no collectors`. A test importing through `src.` keeps
//!   `high`, because `python -m pytest` puts the project directory on
//!   `sys.path` and `src` resolves as a namespace package. Established
//!   means a pytest `pythonpath` setting naming `src`, a `conftest.py` from
//!   the project directory down to the test's that edits `sys.path`, or the
//!   venv's site-packages holding the package or a `.pth` / `__editable__`
//!   install hook.
//!
//! Detection reads directory listings, `pyvenv.cfg`, `.pth` files and the
//! project files named above only. It never runs
//! the interpreter or any code from the checkout.

use crate::analysis::python_env::{
    VenvPytest, project_venv_pytest, project_venv_python, project_venv_site_packages,
};
use crate::domain::{Finding, LanguageId};
use std::collections::BTreeMap;
use std::path::{Component, Path};

const SUGGESTED: &str = "suggested_verify_command: ";
const CONFIDENCE: &str = "suggested_verify_command_confidence: ";
const PER_TEST: &str = "test_verify_command: ";
const PATH_PYTEST: &str = "python -m pytest ";
const PATH_UNITTEST: &str = "python -m unittest ";
const TEST_FILE: &str = "suggested_test_file: ";
const TEST_NODE: &str = "suggested_test_node_id: ";
/// Evidence line naming the static pytest fact behind a venv route.
pub(super) const VENV_PYTEST: &str = "suggested_verify_venv_pytest: ";
/// Evidence line naming the root-relative directory a nested project's verify
/// command runs from. Absent when the command runs from the root.
pub(crate) const VERIFY_CWD: &str = "suggested_verify_cwd: ";
/// Whether `dir` statically owns an installable Python project: a
/// `setup.py`, a `pyproject.toml` declaring `[project]`, `[build-system]` or
/// `[tool.poetry]`, or a `setup.cfg` declaring `[metadata]` or `[options]`.
/// A tool-only configuration file (a lint-only `setup.cfg`, a `tox.ini` or
/// `pytest.ini` inside a test directory) is not ownership evidence: moving
/// the verify cwd there would drop the enclosing project from the import path.
fn owns_python_project(dir: &Path) -> bool {
    let declares = |file: &str, sections: &[&str]| {
        std::fs::read_to_string(dir.join(file)).is_ok_and(|text| {
            text.lines().any(|line| {
                // A header may carry a trailing comment: `[project]  # meta`.
                let line = line.split('#').next().unwrap_or_default().trim();
                sections.iter().any(|section| {
                    // `[project]` or a subtable such as `[project.scripts]`.
                    line == *section
                        || section
                            .strip_suffix(']')
                            .is_some_and(|open| line.starts_with(&format!("{open}.")))
                })
            })
        })
    };
    dir.join("setup.py").is_file()
        || declares(
            "pyproject.toml",
            &["[project]", "[build-system]", "[tool.poetry]"],
        )
        || declares("setup.cfg", &["[metadata]", "[options]"])
}

/// The nearest directory strictly below `root` that owns a Python project
/// ([`owns_python_project`]) and contains `test_file`, as a root-relative
/// POSIX path. `None` when the owning project is the root (or no directory
/// below it owns one), so the command stays root-relative exactly as before.
fn nested_project_dir(root: &Path, test_file: &str) -> Option<String> {
    // The rooted `(cd -- <dir> && ...)` form is POSIX shell syntax and the
    // human card's rooted route is POSIX-only, so Windows keeps the
    // root-relative route.
    if cfg!(windows) {
        return None;
    }
    let path = Path::new(test_file);
    let parts: Vec<&str> = path
        .components()
        .map(|component| match component {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let dirs = parts.split_last()?.1;
    (1..=dirs.len()).rev().find_map(|depth| {
        let dir = dirs[..depth].join("/");
        owns_python_project(&root.join(&dir)).then_some(dir)
    })
}

/// Rewrite the Python findings of one analysis root: choose each finding's
/// project directory, then the interpreter and confidence from that
/// directory's static facts.
///
/// The cwd and the interpreter always come from the same directory: a finding
/// whose commands cannot be moved into its nested project keeps the root
/// decision and the root-relative route. A `test_verify_command:` line for a
/// test outside the nested project stays root-relative with PATH `python`,
/// never this project's venv. When the nested project has no venv but the root
/// has one, PATH `python` may not hold pytest, so the route drops to `medium`.
pub(super) fn apply_at(root: &Path, findings: &mut [Finding]) {
    let mut decisions: BTreeMap<Option<String>, PytestVerifyInterpreter> = BTreeMap::new();
    let root_decision = PytestVerifyInterpreter::at(root);
    for finding in findings
        .iter_mut()
        .filter(|finding| finding.language == Some(LanguageId::Python))
    {
        let nested = finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix(TEST_FILE))
            .and_then(|file| nested_project_dir(root, file))
            .and_then(|dir| {
                let foreign = relativize_to_project(&dir, &mut finding.evidence)?;
                Some((dir, foreign))
            });
        let Some((dir, foreign)) = nested else {
            root_decision.rewrite_evidence(&mut finding.evidence, &[]);
            cap_unestablished_src_import(root, &mut finding.evidence);
            continue;
        };
        let decision = decisions
            .entry(Some(dir.clone()))
            .or_insert_with(|| PytestVerifyInterpreter::at(&root.join(&dir)));
        decision.rewrite_evidence(&mut finding.evidence, &foreign);
        if decision.venv_python.is_none() && root_decision.venv_python.is_some() {
            cap_confidence(&mut finding.evidence, "medium");
        }
        cap_unestablished_src_import(&root.join(&dir), &mut finding.evidence);
    }
}

/// #15619: a pytest route run from `project` whose package lives under
/// `src/` cannot import it unless something puts it on the import path.
/// When nothing statically does, the route is not `high`.
fn cap_unestablished_src_import(project: &Path, evidence: &mut [String]) {
    let pytest_route = evidence
        .iter()
        .find_map(|line| line.strip_prefix(SUGGESTED))
        .is_some_and(|command| command.contains(" -m pytest "));
    if !pytest_route {
        return;
    }
    // pytest's default import mode puts the first directory above a test
    // module without `__init__.py` on `sys.path`; a test inside `src/` can
    // therefore import its own package. Leave that case alone.
    let test_under_src = evidence
        .iter()
        .find_map(|line| line.strip_prefix(TEST_FILE))
        .is_some_and(|file| {
            let file = file.replace('\\', "/");
            file.starts_with("src/") || file.contains("/src/")
        });
    if test_under_src {
        return;
    }
    let test_file = evidence
        .iter()
        .find_map(|line| line.strip_prefix(TEST_FILE))
        .map(Path::new);
    if src_import_unestablished(project, test_file) {
        cap_confidence(evidence, "medium");
    }
}

/// Whether `project` is a `src/`-layout Python project whose package is not
/// statically established as importable from the project directory.
fn src_import_unestablished(project: &Path, test_file: Option<&Path>) -> bool {
    let src = project.join("src");
    // `src/__init__.py` makes `src` itself a package the project directory
    // imports (`from src.module import ...`): not a src layout.
    if src.join("__init__.py").is_file() {
        return false;
    }
    let packages = src_packages(&src);
    if packages.is_empty() || !owns_python_project(project) {
        return false;
    }
    let test_dir = test_file.and_then(Path::parent);
    if !test_imports_bare_src_package(project, test_file, test_dir, &packages) {
        return false;
    }
    !(pytest_pythonpath_names_src(project)
        || conftest_edits_sys_path(project, test_dir)
        || venv_installs_any(project, &packages))
}

/// Whether the test module, or a `conftest.py` pytest loads for it (see
/// [`conftest_dirs`]), may need `src` itself on the import path. This fails
/// closed (#17314): only a positive reading keeps the route `high`.
///
/// `python -m pytest` puts the project directory on `sys.path`, so
/// `from src.pricing import ...` resolves `src` as a namespace package, and a
/// standard-library or installed module needs nothing. Any of these counts as
/// a need: a bare import of one of `packages`; an import of a module that
/// lives beside the project or test (a helper whose own imports are not read);
/// `importlib.import_module` or `__import__` of such a module or of a name the
/// scan cannot read; a `pytest_plugins` assignment; and an unreadable test
/// module.
fn test_imports_bare_src_package(
    project: &Path,
    test_file: Option<&Path>,
    test_dir: Option<&Path>,
    packages: &[String],
) -> bool {
    let Some(test_file) = test_file else {
        return true;
    };
    let Ok(test_text) = std::fs::read_to_string(project.join(test_file)) else {
        return true;
    };
    let dirs = conftest_dirs(project, test_dir);
    let mut texts = vec![test_text];
    for conftest in dirs.iter().map(|dir| dir.join("conftest.py")) {
        match std::fs::read_to_string(&conftest) {
            Ok(text) => texts.push(text),
            // An absent conftest loads nothing; one that exists but cannot be
            // read may import anything.
            Err(_) if !conftest.exists() => {}
            Err(_) => return true,
        }
    }
    let local = |head: &str| {
        if head == RELATIVE_IMPORT {
            return true;
        }
        if head == "src" {
            return false;
        }
        let module = format!("{head}.py");
        dirs.iter()
            .any(|dir| dir.join(&module).is_file() || dir.join(head).is_dir())
    };
    let needs = |head: &str| packages.iter().any(|package| package == head) || local(head);
    texts.iter().any(|text| {
        let code = python_logical_statements(text);
        code.iter().any(|statement| {
            dynamic_import_may_need(statement, "import_module", &needs)
                || dynamic_import_may_need(statement, "__import__", &needs)
                || assigns_pytest_plugins(statement)
        }) || code
            .iter()
            .flat_map(|statement| imported_module_heads(statement))
            .any(&needs)
    })
}

/// Whether `statement` assigns `pytest_plugins` (`pytest_plugins = [...]`,
/// `pytest_plugins += ...`, or a chained `alias = pytest_plugins = [...]`).
/// The name only inside a string or expression is not an assignment.
fn assigns_pytest_plugins(statement: &str) -> bool {
    let Some((targets, _)) = statement.rsplit_once('=') else {
        return false;
    };
    targets.split('=').any(|target| {
        target
            .trim()
            .trim_end_matches(['+', '-', '*', '/', '|', '&', ':'])
            .trim_end()
            .split(':')
            .next()
            .is_some_and(|name| name.trim() == "pytest_plugins")
    })
}

/// Whether a dynamic import call (`call` is `import_module` or `__import__`,
/// with any whitespace before its `(`) in `statement` may need `src` on the
/// path. A literal module name is judged like a static import
/// (`import_module("json")` needs nothing); any other argument cannot be
/// named and counts as a need. A mention with no call (`from importlib
/// import import_module`) is not a call and needs nothing by itself.
fn dynamic_import_may_need(statement: &str, call: &str, needs: &dyn Fn(&str) -> bool) -> bool {
    statement.match_indices(call).any(|(at, _)| {
        let after = statement[at + call.len()..].trim_start();
        let Some(argument) = after.strip_prefix('(') else {
            return false;
        };
        let argument = argument.trim_start();
        let Some(quote) = argument
            .chars()
            .next()
            .filter(|ch| *ch == '"' || *ch == '\'')
        else {
            return true;
        };
        // Only a complete plain literal is read: `"json"` followed by `)` or
        // `,`. Concatenation, escapes or any other expression counts as a need.
        let Some((module, rest)) = argument[1..].split_once(quote) else {
            return true;
        };
        let complete = rest.trim_start().starts_with([')', ',']);
        if !complete || module.contains('\\') {
            return true;
        }
        let head = module.split('.').next().unwrap_or_default();
        head.is_empty() || needs(head)
    })
}

/// The statements of `text` to scan for imports: each logical statement
/// (comments dropped, backslash and bracket continuations joined, `;`-split)
/// and also each physical line, `;`-split. Brackets are counted on raw
/// characters, so an unbalanced bracket inside a string or docstring can join
/// the rest of the file into one statement; the physical lines keep every
/// import that starts a line visible, so a mis-join cannot hide one.
fn python_logical_statements(text: &str) -> Vec<String> {
    let mut statements = Vec::new();
    for line in text.lines() {
        // Also read the whole line: a `#` inside a string (`str('#'); import
        // acme`) must not cut off a later statement. Reading comment text as
        // code can only add a need, never hide one.
        split_statements(line.split('#').next().unwrap_or_default(), &mut statements);
        split_statements(line, &mut statements);
    }
    let mut current = String::new();
    let mut depth = 0_i32;
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or_default();
        let (code, continued) = match code.trim_end().strip_suffix('\\') {
            Some(code) => (code, true),
            None => (code, false),
        };
        for ch in code.chars() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = (depth - 1).max(0),
                _ => {}
            }
        }
        current.push(' ');
        current.push_str(code);
        if !continued && depth == 0 {
            split_statements(&current, &mut statements);
            current.clear();
        }
    }
    split_statements(&current, &mut statements);
    statements
}

/// `;`-separated statements of `line`, plus the text after each `:` so the
/// body of a one-line compound statement (`try: import acme`) is read too.
fn split_statements(line: &str, statements: &mut Vec<String>) {
    for statement in line.split(';') {
        let mut rest = statement;
        loop {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                statements.push(trimmed.to_string());
            }
            match rest.split_once(':') {
                Some((_, after)) => rest = after,
                None => break,
            }
        }
    }
}

/// Head reported for a relative import (`from .helper import x`): a sibling
/// module whose own imports are not read, so it counts as a need.
const RELATIVE_IMPORT: &str = ".";

/// The first dotted segment of each module named by one `import` or
/// `from ... import` statement, or [`RELATIVE_IMPORT`] for a relative one.
fn imported_module_heads(statement: &str) -> Vec<&str> {
    // The keyword may be followed by any whitespace (`import<TAB>acme`).
    let (keyword, rest) = statement
        .split_once(char::is_whitespace)
        .unwrap_or((statement, ""));
    let modules: Vec<&str> = if keyword == "from" {
        rest.split_whitespace().next().into_iter().collect()
    } else if keyword == "import" {
        rest.split(',')
            .filter_map(|item| item.split_whitespace().next())
            .collect()
    } else {
        Vec::new()
    };
    modules
        .into_iter()
        .filter_map(|module| {
            if module.starts_with('.') {
                return Some(RELATIVE_IMPORT);
            }
            module.split('.').next().filter(|head| !head.is_empty())
        })
        .collect()
}

/// Names of the importable packages and modules directly under `src`: a
/// directory holding a `.py` file, or a `.py` file.
fn src_packages(src: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(src) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name.starts_with('_') || name.ends_with(".egg-info") {
            continue;
        }
        if path.is_dir() {
            let has_module = std::fs::read_dir(&path)
                .into_iter()
                .flatten()
                .flatten()
                .any(|child| child.path().extension().is_some_and(|ext| ext == "py"));
            if has_module {
                names.push(name.to_string());
            }
        } else if let Some(stem) = name.strip_suffix(".py") {
            names.push(stem.to_string());
        }
    }
    names
}

/// A pytest `pythonpath` setting (pytest 7+) that names `src`, in any of the
/// configuration files pytest reads at the project directory.
fn pytest_pythonpath_names_src(project: &Path) -> bool {
    ["pyproject.toml", "pytest.ini", "setup.cfg", "tox.ini"]
        .iter()
        .filter_map(|file| std::fs::read_to_string(project.join(file)).ok())
        .any(|text| {
            let mut in_setting = false;
            text.lines().any(|line| {
                let line = line.split('#').next().unwrap_or_default().trim();
                if let Some(rest) = line.strip_prefix("pythonpath") {
                    let rest = rest.trim_start();
                    if rest.starts_with('=') {
                        in_setting = true;
                        return names_src(rest);
                    }
                }
                // An ini continuation line or a TOML array element.
                if in_setting && !line.is_empty() && !line.starts_with('[') && !line.contains('=') {
                    return names_src(line);
                }
                in_setting = false;
                false
            })
        })
}

/// Whether a `pythonpath` value names the `src` directory.
fn names_src(value: &str) -> bool {
    value
        .split(|c: char| c.is_whitespace() || matches!(c, '=' | ',' | '[' | ']' | '"' | '\''))
        .any(|token| matches!(token.trim_end_matches('/'), "src" | "./src"))
}

/// The directories whose `conftest.py` pytest loads for a test in `test_dir`:
/// the project directory and every directory from it down to `test_dir`
/// (`tests/` and `tests/unit/` for `tests/unit/test_x.py`). The walk stays
/// inside the project; a `..` or absolute component ends it.
fn conftest_dirs(project: &Path, test_dir: Option<&Path>) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![project.to_path_buf()];
    let mut current = project.to_path_buf();
    for component in test_dir.into_iter().flat_map(Path::components) {
        let std::path::Component::Normal(name) = component else {
            break;
        };
        current.push(name);
        dirs.push(current.clone());
    }
    dirs
}

/// A `conftest.py` pytest loads for the test (see [`conftest_dirs`]) that
/// edits `sys.path`. Whether the edit names `src` is not checked: any edit is
/// treated as establishing the import, so this never under-reports.
fn conftest_edits_sys_path(project: &Path, test_dir: Option<&Path>) -> bool {
    conftest_dirs(project, test_dir).iter().any(|dir| {
        // Only code counts: a `# sys.path` comment edits nothing.
        std::fs::read_to_string(dir.join("conftest.py")).is_ok_and(|text| {
            text.lines().any(|line| {
                line.split('#')
                    .next()
                    .is_some_and(|code| code.contains("sys.path"))
            })
        })
    })
}

/// Whether the project venv's site-packages holds one of `packages`, an
/// editable-install hook (`__editable__*`), or a `.pth` file naming a `src`
/// directory. No venv, or an unreadable one, establishes nothing.
fn venv_installs_any(project: &Path, packages: &[String]) -> bool {
    let Ok(site) = project_venv_site_packages(project) else {
        return false;
    };
    std::fs::read_dir(site)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            let stem = name.strip_suffix(".py").unwrap_or(name);
            packages.iter().any(|package| package == stem)
                || name.starts_with("__editable__")
                || (name.ends_with(".pth")
                    && std::fs::read_to_string(entry.path()).is_ok_and(|text| {
                        text.lines()
                            .any(|line| line.trim_end_matches('/').ends_with("src"))
                    }))
        })
}

/// Lower the route confidence to `cap` unless it is already at or below it.
fn cap_confidence(evidence: &mut [String], cap: &'static str) {
    let rank = |value: &str| match value {
        "high" => 2,
        "medium" => 1,
        _ => 0,
    };
    for line in evidence.iter_mut() {
        if let Some(current) = line.strip_prefix(CONFIDENCE)
            && rank(current) > rank(cap)
        {
            *line = format!("{CONFIDENCE}{cap}");
        }
    }
}

/// `selector` (a shell-quoted `path::node` token) with the leading `dir/`
/// removed from its path, or `None` when the path is not under `dir`.
fn strip_dir_from_selector(selector: &str, dir: &str) -> Option<String> {
    for quote in ["", "'", "\""] {
        let prefix = format!("{quote}{dir}/");
        if let Some(rest) = selector.strip_prefix(&prefix) {
            return Some(format!("{quote}{rest}"));
        }
    }
    None
}

/// The route decision for one analysis root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PytestVerifyInterpreter {
    /// Root-relative venv interpreter; `None` keeps PATH `python`.
    venv_python: Option<&'static str>,
    pytest: VenvPytest,
}

impl PytestVerifyInterpreter {
    fn at(root: &Path) -> Self {
        Self::from_facts(project_venv_python(root), project_venv_pytest(root))
    }

    fn from_facts(venv_python: Option<&'static str>, pytest: VenvPytest) -> Self {
        if venv_python.is_none() {
            return Self {
                venv_python: None,
                pytest: VenvPytest::NoVenv,
            };
        }
        Self {
            venv_python,
            pytest,
        }
    }

    /// The confidence that replaces the classifier's when the selected venv
    /// does not statically establish pytest; `None` keeps it.
    fn confidence_cap(&self) -> Option<&'static str> {
        match self.pytest {
            VenvPytest::NoVenv | VenvPytest::Present(_) => None,
            VenvPytest::Unknown => Some("medium"),
            VenvPytest::Missing => Some("low"),
        }
    }

    fn pytest_fact(&self) -> &'static str {
        match self.pytest {
            VenvPytest::NoVenv => "no_venv",
            VenvPytest::Present(_) => "present",
            VenvPytest::Missing => "missing",
            VenvPytest::Unknown => "unknown",
        }
    }

    /// Rewrite one Python finding's evidence lines, leaving the lines at the
    /// `foreign` indices (tests outside the nested project) alone. Idempotent:
    /// an already-rewritten command no longer starts with PATH `python`.
    fn rewrite_evidence(&self, evidence: &mut Vec<String>, foreign: &[usize]) {
        let Some(venv_python) = self.venv_python else {
            return;
        };
        let mut suggested = false;
        for (index, line) in evidence.iter_mut().enumerate() {
            if foreign.contains(&index) {
                continue;
            }
            for prefix in [SUGGESTED, PER_TEST] {
                let Some(selector) = line
                    .strip_prefix(prefix)
                    .and_then(|command| command.strip_prefix(PATH_PYTEST))
                else {
                    continue;
                };
                *line = format!("{prefix}{venv_python} -m pytest {selector}");
                suggested |= prefix == SUGGESTED;
            }
        }
        if !suggested {
            return;
        }
        if let Some(cap) = self.confidence_cap() {
            for line in evidence.iter_mut() {
                if line.starts_with(CONFIDENCE) {
                    *line = format!("{CONFIDENCE}{cap}");
                }
            }
        }
        if evidence.iter().any(|line| line.starts_with(VENV_PYTEST)) {
            return;
        }
        let at = evidence
            .iter()
            .position(|line| line.starts_with(CONFIDENCE))
            .map_or(evidence.len(), |at| at + 1);
        evidence.insert(at, format!("{VENV_PYTEST}{}", self.pytest_fact()));
    }
}

/// Move the PATH pytest commands of `evidence` into the project `dir` and name
/// it. Returns the indices of `test_verify_command:` lines left root-relative
/// because their test lies outside `dir`, or `None` (evidence untouched) when
/// the suggested command cannot be moved, so the caller keeps the root route.
/// A finding already carrying a cwd was moved before and returns `Some`.
fn relativize_to_project(dir: &str, evidence: &mut Vec<String>) -> Option<Vec<usize>> {
    if evidence.iter().any(|line| line.starts_with(VERIFY_CWD)) {
        // Already moved: a per-test line still spelled with PATH `python`
        // either names a test outside `dir` or there is no venv to apply.
        return Some(
            evidence
                .iter()
                .enumerate()
                .filter(|(_, line)| {
                    line.strip_prefix(PER_TEST)
                        .is_some_and(|command| command.starts_with(PATH_PYTEST))
                })
                .map(|(index, _)| index)
                .collect(),
        );
    }
    let value = |prefix: &str| {
        evidence
            .iter()
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::to_string)
    };
    let suggested = value(SUGGESTED)?;
    if let Some(selector) = suggested.strip_prefix(PATH_UNITTEST) {
        // #15500: a nested project's unittest route runs from `dir` with the
        // module path below it, exactly like the pytest route.
        let rest = strip_dir_from_unittest_selector(selector, dir)?;
        return Some(move_into_project(
            dir,
            evidence,
            &suggested,
            &format!("{PATH_UNITTEST}{rest}"),
        ));
    }
    if !suggested.starts_with(PATH_PYTEST) {
        return None;
    }
    let relative_suggested = {
        let exact = value(TEST_FILE)
            .zip(value(TEST_NODE))
            .and_then(|(file, node)| {
                let name = node.strip_prefix(&file)?.strip_prefix("::")?.to_string();
                let rel = file.strip_prefix(dir)?.strip_prefix('/')?.to_string();
                crate::domain::python_pytest_verify_display(&rel, &name, cfg!(windows))
            });
        match exact {
            Some(command) => command,
            None => {
                let selector = suggested.strip_prefix(PATH_PYTEST).unwrap_or_default();
                let rest = strip_dir_from_selector(selector, dir)?;
                format!("{PATH_PYTEST}{rest}")
            }
        }
    };
    Some(move_into_project(
        dir,
        evidence,
        &suggested,
        &relative_suggested,
    ))
}

/// Name `dir` as the verify cwd, replace the suggested command with its
/// project-relative form and move every per-test pytest or unittest line
/// under `dir` with it. Returns the indices of per-test lines left
/// root-relative because their test lies outside `dir`.
fn move_into_project(
    dir: &str,
    evidence: &mut Vec<String>,
    suggested: &str,
    relative_suggested: &str,
) -> Vec<usize> {
    let at = evidence
        .iter()
        .position(|line| line.starts_with(CONFIDENCE))
        .map_or(evidence.len(), |at| at + 1);
    evidence.insert(at, format!("{VERIFY_CWD}{dir}"));
    let mut foreign = Vec::new();
    for (index, line) in evidence.iter_mut().enumerate() {
        if let Some(command) = line.strip_prefix(SUGGESTED) {
            if command == suggested {
                *line = format!("{SUGGESTED}{relative_suggested}");
            }
        } else if let Some(command) = line.strip_prefix(PER_TEST) {
            let moved = if let Some(selector) = command.strip_prefix(PATH_PYTEST) {
                strip_dir_from_selector(selector, dir).map(|rest| format!("{PATH_PYTEST}{rest}"))
            } else if let Some(selector) = command.strip_prefix(PATH_UNITTEST) {
                strip_dir_from_unittest_selector(selector, dir)
                    .map(|rest| format!("{PATH_UNITTEST}{rest}"))
            } else {
                None
            };
            match moved {
                Some(rest) => *line = format!("{PER_TEST}{rest}"),
                None => foreign.push(index),
            }
        }
    }
    foreign
}

/// `selector` (a shell-quoted dotted `module.Class.test` token) with the
/// module prefix of `dir` (`py/sub` -> `py.sub.`) removed, or `None` when the
/// module does not lie under `dir`.
fn strip_dir_from_unittest_selector(selector: &str, dir: &str) -> Option<String> {
    let dotted = dir.replace('/', ".");
    if let Some(rest) = selector.strip_prefix(&format!("{dotted}.")) {
        return Some(rest.to_string());
    }
    for quote in ['\'', '"'] {
        let Some(rest) = selector.strip_prefix(&format!("{quote}{dotted}.")) else {
            continue;
        };
        // The directory was what needed quoting (`'py work.tests.t'.C.m`):
        // a module left plain is spelled unquoted, exactly as the shared
        // unittest display spells it, so the card still recognizes it.
        let (module, tail) = rest.split_once(quote)?;
        let plain = !module.is_empty()
            && module
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        return Some(if plain {
            format!("{module}{tail}")
        } else {
            format!("{quote}{rest}")
        });
    }
    None
}

#[cfg(test)]
mod tests;
