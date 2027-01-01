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
//!   A `python -m unittest` route names it too (#20823): the test imports the
//!   project's dependencies there, and `unittest` is in every venv.
//! - When that venv statically lacks pytest, or its layout cannot be read
//!   statically, the route confidence drops below `high`.
//! - A Windows-layout project venv caps a PATH pytest command at medium.
//!   The selected PATH interpreter may differ from the project interpreter.
//! - With no project venv nothing changes: the command keeps PATH `python` at
//!   its existing confidence. A static producer cannot know whether system
//!   Python has pytest, and a probe would make reports host-dependent;
//!   `ripr doctor` checks the PATH interpreter instead.
//!
//! - A test file under a nested Python project (a directory below the root
//!   that owns the test file and statically declares a project: `setup.py`,
//!   or a `pyproject.toml` / `setup.cfg` with a packaging section, #15302) is
//!   verified from that directory (POSIX only; Windows keeps the root route
//!   at most `medium`, #14230):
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

mod django_settings;
mod import_scan;
mod related_routes;
mod root_venv;
mod unittest_pytest_route;
use crate::analysis::python_env::{
    VenvPytest, project_venv_pytest, project_venv_python, project_venv_site_packages,
};
use crate::domain::{Finding, LanguageId};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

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
pub(super) fn owns_python_project(dir: &Path) -> bool {
    let declares = |file: &str, sections: &[&str]| {
        crate::bounded_input::read_repository_artifact(dir.join(file)).is_ok_and(|text| {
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
pub(super) fn nested_project_dir(root: &Path, test_file: &str) -> Option<String> {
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
/// decision and the root-relative route. A related pytest test with its own
/// nested project venv can run from that project even without a suggested
/// repair. Other foreign tests keep their root-relative PATH commands.
/// When the nested project has no venv but the root has one, PATH `python`
/// may not hold pytest, so the route drops to `medium` unless the project
/// runs in the root venv as a uv workspace member or a Poetry path dependency.
///
/// Windows keeps the root-relative route, because the rooted
/// `(cd -- <dir> && ...)` form every surface prints is POSIX shell syntax.
/// Run from the root, pytest may not import the nested project's own package,
/// so that route is not `high` there (#14230): the same checkout reads the
/// same nested project on every platform, and only the route differs.
pub(super) fn apply_at(root: &Path, findings: &mut [Finding], tests: &[super::PythonTest]) {
    apply_at_on(root, findings, tests, cfg!(windows));
}

fn apply_at_on(root: &Path, findings: &mut [Finding], tests: &[super::PythonTest], windows: bool) {
    let mut decisions: BTreeMap<Option<String>, PytestVerifyInterpreter> = BTreeMap::new();
    let root_decision = PytestVerifyInterpreter::at(root);
    let mut root_venv_projects: BTreeMap<String, bool> = BTreeMap::new();
    let mut related = (!windows && !tests.is_empty() && !findings.is_empty())
        .then(|| related_routes::Resolver::new(tests));
    for finding in findings
        .iter_mut()
        .filter(|finding| finding.language == Some(LanguageId::Python))
    {
        let plan = related
            .as_mut()
            .map(|resolver| resolver.plan(root, finding))
            .unwrap_or_default();
        let nested = finding
            .evidence
            .iter()
            .find_map(|line| line.strip_prefix(TEST_FILE))
            .and_then(|file| nested_project_dir(root, file))
            .filter(|dir| {
                !*root_venv_projects.entry(dir.clone()).or_insert_with(|| {
                    root_venv::runs_in_the_root_venv(root, dir, root_decision.venv_python)
                })
            })
            .and_then(|dir| {
                let mut moved = finding.evidence.clone();
                let foreign = relativize_to_project(&dir, &mut moved)?;
                Some((dir, moved, foreign))
            });
        // On Windows the route POSIX would move into the project stays at
        // the root, below `high`, and gets the root route's other caps.
        let kept_at_root = windows && nested.is_some();
        let nested = if kept_at_root {
            if let Some((dir, _, _)) = &nested
                && finding.evidence.iter().any(|line| {
                    line.strip_prefix(SUGGESTED)
                        .is_some_and(|cmd| cmd.starts_with(PATH_PYTEST))
                })
                && crate::analysis::confined_path::confined_nested_directory(root, dir).is_some()
                && !finding
                    .evidence
                    .iter()
                    .any(|line| line.starts_with(crate::domain::WINDOWS_PYTEST_PROJECT_CWD))
            {
                finding.evidence.push(format!(
                    "{}{dir}",
                    crate::domain::WINDOWS_PYTEST_PROJECT_CWD
                ));
            }
            None
        } else {
            nested.map(|(dir, moved, foreign)| {
                finding.evidence = moved;
                (dir, foreign)
            })
        };
        related_routes::apply(
            &mut finding.evidence,
            plan,
            nested.as_ref().map(|(dir, _)| dir.as_str()),
        );
        let Some((dir, foreign)) = nested else {
            if kept_at_root {
                cap_confidence(&mut finding.evidence, "medium");
            }
            let test_file = project_test_file(&finding.evidence, None);
            django_settings::route_through_manage_py(
                root,
                test_file.as_deref(),
                &[],
                &mut finding.evidence,
            );
            django_settings::cap_unconfigured_django(
                root,
                test_file.as_deref(),
                &mut finding.evidence,
            );
            unittest_pytest_route::route_unittest_through_pytest(
                root,
                root,
                &[],
                &mut finding.evidence,
                windows,
            );
            root_decision.rewrite_evidence(&mut finding.evidence, &[]);
            cap_unestablished_src_import(root, None, &mut finding.evidence);
            root_decision.rewrite_unittest(&mut finding.evidence, &[]);
            continue;
        };
        let decision = decisions
            .entry(Some(dir.clone()))
            .or_insert_with(|| PytestVerifyInterpreter::at(&root.join(&dir)));
        if decision.venv_python.is_none() && root_decision.venv_python.is_some() {
            cap_confidence(&mut finding.evidence, "medium");
        }
        let project = root.join(&dir);
        let test_file = project_test_file(&finding.evidence, Some(&dir));
        django_settings::route_through_manage_py(
            &project,
            test_file.as_deref(),
            &foreign,
            &mut finding.evidence,
        );
        django_settings::cap_unconfigured_django(
            &project,
            test_file.as_deref(),
            &mut finding.evidence,
        );
        unittest_pytest_route::route_unittest_through_pytest(
            root,
            &project,
            &foreign,
            &mut finding.evidence,
            windows,
        );
        decision.rewrite_evidence(&mut finding.evidence, &foreign);
        cap_unestablished_src_import(&project, Some(&dir), &mut finding.evidence);
        decision.rewrite_unittest(&mut finding.evidence, &foreign);
    }
}

/// The finding's test file relative to the directory its command runs from:
/// `nested_dir` (root-relative) is stripped when the file lies under it.
fn project_test_file(evidence: &[String], nested_dir: Option<&str>) -> Option<PathBuf> {
    let file = evidence
        .iter()
        .find_map(|line| line.strip_prefix(TEST_FILE))?;
    let prefix = nested_dir.map(|dir| format!("{dir}/"));
    let rebased = prefix
        .as_deref()
        .and_then(|prefix| file.strip_prefix(prefix))
        .unwrap_or(file);
    Some(PathBuf::from(rebased))
}

/// #15619: a pytest route run from `project` whose package lives under
/// `src/` cannot import it unless something puts it on the import path.
/// When nothing statically does, the route is not `high`.
/// `nested_dir` is the project directory relative to the analysis root when
/// the project is nested; the test-file evidence is rebased onto it once.
fn cap_unestablished_src_import(project: &Path, nested_dir: Option<&str>, evidence: &mut [String]) {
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
        .map(|file| {
            let prefix = nested_dir.map(|dir| format!("{dir}/"));
            match prefix
                .as_deref()
                .and_then(|prefix| file.strip_prefix(prefix))
            {
                Some(rebased) => Path::new(rebased),
                None => Path::new(file),
            }
        });
    if src_import_unestablished(project, test_file) {
        cap_confidence(evidence, "medium");
    }
}

/// Whether the project at `root` is a `src/`-layout Python project whose
/// package no static fact makes importable for an arbitrary test (#17341):
/// the reading the route confidence uses, with no test file to clear the
/// import need. `ripr doctor` reads it to say that the printed pytest command
/// needs the project installed first.
pub(crate) fn src_layout_import_unestablished(root: &Path) -> bool {
    src_import_unestablished(root, None)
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
    match src_import_need(project, test_file, test_dir, &packages) {
        SrcImportNeed::None => return false,
        // A module pytest loads that cannot be read or tokenized can fail
        // collection whatever the path setup is: no evidence clears it.
        SrcImportNeed::Unreadable | SrcImportNeed::HelperBound => return true,
        SrcImportNeed::Import => {}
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
/// a need: a bare import of one of `packages`; an import of a local helper
/// module that cannot be read, cannot be resolved, cycles, or exceeds the bound,
/// or whose own imports still need `src` on the path; `importlib.import_module`
/// or `__import__` of such a module or of anything but a complete plain string
/// literal; a relative import; the name `pytest_plugins` in code or as a literal
/// key written on the current module; and a module that cannot be read or
/// tokenized. Local helpers beside the project or test are followed one or
/// more levels with the same rules (#17317).
fn src_import_need(
    project: &Path,
    test_file: Option<&Path>,
    test_dir: Option<&Path>,
    packages: &[String],
) -> SrcImportNeed {
    let Some(test_file) = test_file else {
        return SrcImportNeed::Import;
    };
    let Ok(test_text) = crate::bounded_input::read_repository_artifact(project.join(test_file))
    else {
        return SrcImportNeed::Unreadable;
    };
    let dirs = conftest_dirs(project, test_dir);
    let mut texts = vec![test_text];
    for conftest in dirs.iter().map(|dir| dir.join("conftest.py")) {
        match crate::bounded_input::read_repository_artifact(&conftest) {
            Ok(text) => texts.push(text),
            // An absent conftest loads nothing; one that exists but cannot be
            // read may import anything.
            Err(_) if !conftest.exists() => {}
            Err(_) => return SrcImportNeed::Unreadable,
        }
    }
    let mut need = SrcImportNeed::None;
    let mut chain = std::collections::HashSet::<std::path::PathBuf>::new();
    for text in texts {
        match absorb_src_import_module(&text, 0, &dirs, packages, &mut chain, &mut need) {
            SrcImportNeed::Unreadable => return SrcImportNeed::Unreadable,
            SrcImportNeed::HelperBound => return SrcImportNeed::HelperBound,
            SrcImportNeed::None | SrcImportNeed::Import => {}
        }
    }
    need
}

/// Read one module's import facts, following local helpers up to
/// [`LOCAL_HELPER_IMPORT_DEPTH`]. `chain` holds helper paths on the current
/// follow chain for cycle detection.
fn absorb_src_import_module(
    text: &str,
    depth: usize,
    dirs: &[std::path::PathBuf],
    packages: &[String],
    chain: &mut std::collections::HashSet<std::path::PathBuf>,
    need: &mut SrcImportNeed,
) -> SrcImportNeed {
    let Some(facts) = import_scan::scan(text) else {
        return SrcImportNeed::Unreadable;
    };
    if facts.relative || facts.pytest_plugins {
        *need = SrcImportNeed::Import;
    }
    if facts.dynamic.iter().any(|head| {
        head.as_deref()
            .is_none_or(|head| import_counts_as_need(head, dirs, packages))
    }) {
        *need = SrcImportNeed::Import;
    }
    for head in &facts.heads {
        if bare_package_import(head, packages) {
            if depth == 0 {
                *need = SrcImportNeed::Import;
            } else {
                return SrcImportNeed::HelperBound;
            }
        }
    }
    let mut modules = facts.module_paths.clone();
    for head in &facts.heads {
        if !modules
            .iter()
            .any(|module| module == head || module.starts_with(&format!("{head}.")))
        {
            modules.push(head.clone());
        }
    }
    for module in modules {
        if module == "src" || module.starts_with("src.") {
            continue;
        }
        if bare_package_import(module.split('.').next().unwrap_or(&module), packages) {
            if depth == 0 {
                *need = SrcImportNeed::Import;
            } else {
                return SrcImportNeed::HelperBound;
            }
            continue;
        }
        let Some(path) = resolve_local_helper_module(dirs, &module) else {
            if local_module_head_present(dirs, &module) {
                *need = SrcImportNeed::Import;
            }
            continue;
        };
        if depth >= LOCAL_HELPER_IMPORT_DEPTH || chain.contains(&path) {
            return SrcImportNeed::HelperBound;
        }
        let helper_text = match crate::bounded_input::read_repository_artifact(&path) {
            Ok(text) => text,
            Err(_) => return SrcImportNeed::Unreadable,
        };
        chain.insert(path.clone());
        let status = absorb_src_import_module(&helper_text, depth + 1, dirs, packages, chain, need);
        chain.remove(&path);
        if matches!(
            status,
            SrcImportNeed::Unreadable | SrcImportNeed::HelperBound
        ) {
            return status;
        }
    }
    SrcImportNeed::None
}

/// How many helper modules the src-layout import scan may follow (#17317).
const LOCAL_HELPER_IMPORT_DEPTH: usize = 5;

/// Whether `head` names a `src/` package member that needs the layout on the path.
fn bare_package_import(head: &str, packages: &[String]) -> bool {
    packages.iter().any(|package| package == head)
}

/// Whether an absolute import head names a module file or package beside the project or test.
fn local_module_head_present(dirs: &[std::path::PathBuf], module: &str) -> bool {
    let head = module.split('.').next().unwrap_or(module);
    head != "src" && local_module(dirs, head)
}

/// Resolve a dotted module name to a workspace helper file pytest may load.
fn resolve_local_helper_module(
    dirs: &[std::path::PathBuf],
    module: &str,
) -> Option<std::path::PathBuf> {
    let rel = module.replace('.', "/");
    for dir in dirs {
        // Match Python import machinery: a package directory wins over a sibling
        // `name.py` when both exist beside the same parent.
        let init = dir.join(&rel).join("__init__.py");
        if init.is_file() {
            return Some(init);
        }
        let py = dir.join(format!("{rel}.py"));
        if py.is_file() {
            return Some(py);
        }
    }
    None
}

/// Whether a dynamic-import argument counts as a need before following helpers.
fn import_counts_as_need(head: &str, dirs: &[std::path::PathBuf], packages: &[String]) -> bool {
    bare_package_import(head, packages) || local_module_head_present(dirs, head)
}

/// What the modules pytest loads for a test need from the import path.
enum SrcImportNeed {
    /// Nothing they import needs `src` on `sys.path`.
    None,
    /// Something may need `src` on `sys.path`; path evidence can establish it.
    Import,
    /// A followed helper hits a bare package import, a cycle or the depth
    /// bound: fail closed even when path evidence would clear a direct import
    /// (#17317).
    HelperBound,
    /// A module cannot be read or tokenized; no path evidence clears it.
    Unreadable,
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
        .filter_map(|file| crate::bounded_input::read_repository_artifact(project.join(file)).ok())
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

fn local_module(dirs: &[std::path::PathBuf], head: &str) -> bool {
    let module = format!("{head}.py");
    dirs.iter()
        .any(|dir| dir.join(&module).is_file() || dir.join(head).is_dir())
}

/// A `conftest.py` pytest loads for the test (see [`conftest_dirs`]) whose
/// code adds the project's own `src` directory to `sys.path`
/// (`sys.path.insert(0, "src")`, or `os.path.join(os.path.dirname(__file__),
/// "..", "src")` from `tests/`). The added directory is rebuilt from the
/// call and must resolve, through the file system, to `project/src`: a comment, `print(sys.path)`, `'vendor'` or
/// `'vendor/src'` is not evidence.
fn conftest_edits_sys_path(project: &Path, test_dir: Option<&Path>) -> bool {
    let Ok(project) = std::path::absolute(project) else {
        return false;
    };
    // Python resolves a `sys.path` entry through the file system, so
    // `jump/../src` follows a `jump` symlink before `..` applies. Compare
    // canonical paths; an entry that does not exist adds nothing.
    let Ok(target) = std::fs::canonicalize(project.join("src")) else {
        return false;
    };
    let dirs = conftest_dirs(&project, test_dir);
    dirs.iter().any(|dir| {
        crate::bounded_input::read_repository_artifact(dir.join("conftest.py"))
            .ok()
            .and_then(|text| {
                import_scan::scan_with_local_imports(&text, |head| local_module(&dirs, head))
            })
            .is_some_and(|facts| {
                facts.path_edits.iter().any(|edit| {
                    path_edit_target(&project, dir, edit)
                        .and_then(|added| std::fs::canonicalize(added).ok())
                        .is_some_and(|added| added == target)
                })
            })
    })
}

/// The directory `edit` adds when pytest runs from `project` and the edit
/// sits in `module_dir`'s `conftest.py`, before the file system resolves it.
fn path_edit_target(
    project: &Path,
    module_dir: &Path,
    edit: &import_scan::PathEdit,
) -> Option<std::path::PathBuf> {
    let mut path = match edit.from_module_dir {
        Some(up) => {
            let mut base = module_dir.to_path_buf();
            for _ in 0..up {
                if !base.pop() {
                    return None;
                }
            }
            base
        }
        None => project.to_path_buf(),
    };
    for part in &edit.parts {
        // `push` of an absolute part replaces the base, as `os.path.join`
        // and `Path /` do.
        path.push(part);
    }
    Some(path)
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
                    && crate::bounded_input::read_repository_artifact(entry.path()).is_ok_and(
                        |text| {
                            text.lines()
                                .any(|line| line.trim_end_matches('/').ends_with("src"))
                        },
                    ))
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
        if cfg!(windows) {
            return Self::windows_at(root);
        }
        Self::from_facts(project_venv_python(root), project_venv_pytest(root))
    }

    fn windows_at(root: &Path) -> Self {
        let has_venv = [".venv/Scripts/python.exe", "venv/Scripts/python.exe"]
            .iter()
            .any(|path| root.join(path).is_file());
        Self {
            venv_python: None,
            pytest: if has_venv {
                VenvPytest::Unknown
            } else {
                VenvPytest::NoVenv
            },
        }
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
            if self.pytest == VenvPytest::Unknown
                && evidence
                    .iter()
                    .filter_map(|line| line.strip_prefix(SUGGESTED))
                    .any(|command| command.starts_with(PATH_PYTEST))
            {
                cap_confidence(evidence, "medium");
            }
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

    /// Name the venv interpreter in the unittest commands of `evidence`, with
    /// the same `foreign` exemption as [`Self::rewrite_evidence`]. Runs after
    /// the Django pass, which reads the PATH spelling and may choose
    /// `manage.py test` instead. The confidence stays: `unittest` needs no
    /// install.
    fn rewrite_unittest(&self, evidence: &mut [String], foreign: &[usize]) {
        let Some(venv_python) = self.venv_python else {
            return;
        };
        for (index, line) in evidence.iter_mut().enumerate() {
            if foreign.contains(&index) {
                continue;
            }
            for prefix in [SUGGESTED, PER_TEST] {
                if let Some(label) = line
                    .strip_prefix(prefix)
                    .and_then(|command| command.strip_prefix(PATH_UNITTEST))
                {
                    *line = format!("{prefix}{venv_python} -m unittest {label}");
                    break;
                }
            }
        }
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
#[cfg(test)]
mod unittest_pytest_route_tests;
