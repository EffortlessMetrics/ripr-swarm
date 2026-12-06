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
//! Detection reads directory listings, `pyvenv.cfg` and the project files
//! named above only. It never runs
//! the interpreter or any code from the checkout.

use crate::analysis::python_env::{VenvPytest, project_venv_pytest, project_venv_python};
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
            continue;
        };
        let decision = decisions
            .entry(Some(dir.clone()))
            .or_insert_with(|| PytestVerifyInterpreter::at(&root.join(&dir)));
        decision.rewrite_evidence(&mut finding.evidence, &foreign);
        if decision.venv_python.is_none() && root_decision.venv_python.is_some() {
            cap_confidence(&mut finding.evidence, "medium");
        }
    }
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
                match strip_dir_from_selector(selector, dir) {
                    Some(rest) => format!("{PATH_PYTEST}{rest}"),
                    None => return None,
                }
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
