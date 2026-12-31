//! Docstring examples that the project runs in a way rule 26 does not read
//! (#23468).
//!
//! A tox command with a target, a workflow step or `doctest.testmod(..)` in a
//! test file may run the examples of a changed function. Which examples they
//! collect is not read, so no test relates and nothing is credited; but "no
//! test reaches this function" would be a wrong statement about it.

#[cfg(test)]
mod tests;

use super::read_bounded;
use crate::analysis::committed_source::read_dir_at;
use crate::analysis::language::python::module_constants::mentions_identifier;
use crate::analysis::language::python::static_limits::PythonStaticLimit;
use crate::analysis::language::python::{PythonOwner, PythonTest};
use crate::domain::{OwnerKind, StaticLimitKind};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const EVIDENCE_MARKER: &str = "examples in its docstring run through";

/// Files of the project root that start its test commands.
const COMMAND_FILES: [&str; 9] = [
    "tox.ini",
    "setup.cfg",
    "pytest.ini",
    "pyproject.toml",
    "noxfile.py",
    "Makefile",
    "justfile",
    "runtests.py",
    "tox.toml",
];

/// The most workflow files read from `.github/workflows`.
const MAX_WORKFLOWS: usize = 32;

/// Records on each function of a changed file whose docstring has an example
/// that calls it the place that starts the project's doctests.
pub(in crate::analysis::language::python) fn mark_examples_run_elsewhere(
    owners: &mut [PythonOwner],
    tests: &[PythonTest],
    sources: &HashMap<PathBuf, String>,
    changed: &[&Path],
    root: &Path,
) {
    let mut place: Option<Option<String>> = None;
    for owner in owners {
        if !changed.contains(&owner.file.as_path())
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
            )
            || !sources
                .get(&owner.file)
                .is_some_and(|source| has_own_example(source, owner))
        {
            continue;
        }
        let place = place.get_or_insert_with(|| start_of_doctests(tests, sources, root));
        if place.is_none() {
            return;
        }
        owner.class_facts.doctests_started_by.clone_from(place);
    }
}

/// Whether a `>>>` example inside the function's own lines calls it.
fn has_own_example(source: &str, owner: &PythonOwner) -> bool {
    let lines = owner.end_line.saturating_sub(owner.start_line) + 1;
    source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(lines)
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix(">>> ")
                .or_else(|| line.strip_prefix("... "))
        })
        .any(|example| {
            example.contains(&format!("{}(", owner.name))
                && mentions_identifier(example, &owner.name)
        })
}

/// The first place that starts doctests: a command file, a workflow, or a test
/// file that hands a module to `doctest`.
fn start_of_doctests(
    tests: &[PythonTest],
    sources: &HashMap<PathBuf, String>,
    root: &Path,
) -> Option<String> {
    let starts = |path: &Path| {
        read_bounded(path).is_some_and(|text| {
            text.lines()
                .any(|line| line.contains("--doctest-modules") && !line.trim().starts_with('#'))
        })
    };
    if let Some(name) = COMMAND_FILES.iter().find(|name| starts(&root.join(name))) {
        return Some((*name).to_string());
    }
    let mut workflows: Vec<PathBuf> = read_dir_at(&root.join(".github/workflows"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "yml" || extension == "yaml")
        })
        .collect();
    workflows.sort();
    if let Some(name) = workflows
        .iter()
        .take(MAX_WORKFLOWS)
        .find(|path| starts(path))
        .and_then(|path| path.file_name())
    {
        return Some(format!(".github/workflows/{}", name.to_string_lossy()));
    }
    let files: BTreeSet<&Path> = tests.iter().map(|test| test.file.as_path()).collect();
    files
        .into_iter()
        .find(|file| {
            sources
                .get(*file)
                .is_some_and(|text| hands_a_module_over(text))
        })
        .map(|file| file.to_string_lossy().replace('\\', "/"))
}

/// `doctest.testmod(pkg.it)`, `doctest.DocTestSuite(it)`. A bare `testmod()`
/// runs the examples of the test file itself.
fn hands_a_module_over(text: &str) -> bool {
    mentions_identifier(text, "doctest")
        && ["testmod(", "DocTestSuite("].iter().any(|call| {
            text.match_indices(call)
                .any(|(at, _)| !text[at + call.len()..].trim_start().starts_with(')'))
        })
}

/// The limit of a function no test relates to.
pub(in crate::analysis::language::python) fn examples_run_elsewhere_limit(
    owner: &PythonOwner,
    related: bool,
) -> Option<PythonStaticLimit> {
    let place = owner
        .class_facts
        .doctests_started_by
        .as_deref()
        .filter(|_| !related)?;
    let name = &owner.name;
    Some(PythonStaticLimit {
        kind: StaticLimitKind::OpaqueCustomAssertionHelper,
        evidence: format!(
            "static_limit opaque_custom_assertion_helper: `{name}` may be tested by the {EVIDENCE_MARKER} `{place}`"
        ),
        missing: format!(
            "Static limit `opaque_custom_assertion_helper`: the docstring of `{name}` has examples that call it, and `{place}` starts doctests; ripr does not read which examples run there, so it does not claim that no test reaches `{name}`. Run the doctests to check this change."
        ),
    })
}

pub(in crate::analysis::language::python) fn is_examples_run_elsewhere_limit(
    limit: &PythonStaticLimit,
) -> bool {
    limit.evidence.contains(EVIDENCE_MARKER)
}
