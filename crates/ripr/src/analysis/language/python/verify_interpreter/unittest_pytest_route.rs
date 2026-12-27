//! #21870: suggest `python -m pytest path::Class::method` for `unittest.TestCase`
//! tests when the project directory configures pytest, so settings such as
//! `pythonpath` apply. Django's own runner (#18098) still wins when it
//! rewrites the unittest route earlier.

use super::{CONFIDENCE, PER_TEST, SUGGESTED, TEST_FILE, TEST_NODE};
use std::path::Path;

const QUALIFIED: &str = "suggested_test_qualified_name: ";

/// After the Django pass, rewrite a remaining `python -m unittest` suggested
/// route into pytest when the project declares pytest configuration. Also
/// updates the stored pytest node id and every per-test line in the same
/// module.
pub(super) fn route_unittest_through_pytest(
    workspace_root: &Path,
    project: &Path,
    foreign: &[usize],
    evidence: &mut Vec<String>,
    windows: bool,
) {
    if !super::super::collection_config::directory_statically_configures_pytest(
        workspace_root,
        project,
    ) {
        return;
    }
    let Some(suggested) = evidence
        .iter()
        .find_map(|line| line.strip_prefix(SUGGESTED))
        .map(str::to_string)
    else {
        return;
    };
    if !command_names_unittest(&suggested) {
        return;
    }
    let Some(file) = evidence
        .iter()
        .find_map(|line| line.strip_prefix(TEST_FILE))
        .map(str::to_string)
    else {
        return;
    };
    let Some(pytest_cmd) =
        rewrite_unittest_command(&suggested, &file, windows).or_else(|| {
            evidence
                .iter()
                .find_map(|line| line.strip_prefix(QUALIFIED))
                .and_then(|qualified| {
                    let node = qualified.replace('.', "::");
                    crate::domain::python_pytest_verify_display(&file, &node, windows)
                })
        })
    else {
        return;
    };
    for line in evidence.iter_mut() {
        if line
            .strip_prefix(SUGGESTED)
            .is_some_and(|command| command == suggested)
        {
            *line = format!("{SUGGESTED}{pytest_cmd}");
        }
    }
    if let Some(qualified) = evidence
        .iter()
        .find_map(|line| line.strip_prefix(QUALIFIED))
        .map(str::to_string)
    {
        let node = format!("{file}::{}", qualified.replace('.', "::"));
        if let Some(line) = evidence.iter_mut().find(|line| line.starts_with(TEST_NODE)) {
            *line = format!("{TEST_NODE}{node}");
        } else {
            let at = evidence
                .iter()
                .position(|line| line.starts_with(CONFIDENCE))
                .map_or(evidence.len(), |at| at + 1);
            evidence.insert(at, format!("{TEST_NODE}{node}"));
        }
    }
    for (index, line) in evidence.iter_mut().enumerate() {
        if foreign.contains(&index) {
            continue;
        }
        let Some(rest) = line.strip_prefix(PER_TEST) else {
            continue;
        };
        let Some((command, name)) = rest.rsplit_once(" (") else {
            continue;
        };
        let Some(test_name) = name.strip_suffix(')') else {
            continue;
        };
        let Some(converted) = rewrite_unittest_command(command, &file, windows) else {
            continue;
        };
        *line = format!("{PER_TEST}{converted} ({test_name})");
    }
}

fn command_names_unittest(command: &str) -> bool {
    command.contains(" -m unittest ")
}

fn rewrite_unittest_command(command: &str, file: &str, windows: bool) -> Option<String> {
    let label = command.split(" -m unittest ").nth(1)?;
    crate::domain::python_pytest_verify_display_for_unittest_label(file, label, windows)
}