//! Related-test evidence can name several projects even when there is no repair
//! placement. Resolve each emitted pytest selector from its own source test.

use super::{PER_TEST, nested_project_dir};
use crate::analysis::language::python::{
    PythonFramework, PythonTest, normalized_path, related_tests,
};
use crate::analysis::python_env::{VenvPytest, project_venv_pytest, project_venv_python};
use crate::domain::Finding;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone)]
pub(super) struct Route<'a> {
    dir: String,
    command: String,
    name: &'a str,
}

pub(super) struct Resolver<'a> {
    lookup: related_tests::TestLookup<'a>,
    projects: HashMap<&'a Path, Option<(String, &'static str)>>,
}

impl<'a> Resolver<'a> {
    pub(super) fn new(tests: &'a [PythonTest]) -> Self {
        Self {
            lookup: related_tests::TestLookup::new(tests),
            projects: HashMap::new(),
        }
    }

    /// Bind each emitted per-test line to its source before the repair route
    /// shortens paths. Two distinct files can otherwise acquire the same
    /// displayed selector when only one lies below the repair cwd.
    pub(super) fn plan(&mut self, root: &Path, finding: &Finding) -> Vec<Option<Route<'a>>> {
        if !finding
            .evidence
            .iter()
            .any(|line| line.starts_with(PER_TEST))
        {
            return Vec::new();
        }
        let mut routes = HashMap::new();
        for row in &finding.related_tests {
            for test in self
                .lookup
                .matching(row)
                .filter(|t| t.line == row.line && t.framework == PythonFramework::Pytest)
            {
                let file = normalized_path(&test.file);
                let Some(parent) = test.file.parent() else {
                    continue;
                };
                let project = self.projects.entry(parent).or_insert_with(|| {
                    let dir = nested_project_dir(root, &file)?;
                    let project = root.join(&dir);
                    let python = project_venv_python(&project)?;
                    // A venv that is read and holds no pytest cannot run the
                    // selector, so the test keeps its root-relative command.
                    // An unreadable layout routes, as the repair route does.
                    (project_venv_pytest(&project) != VenvPytest::Missing).then_some((dir, python))
                });
                let Some((dir, python)) = project else {
                    continue;
                };
                let Some(relative) = file
                    .strip_prefix(dir.as_str())
                    .and_then(|s| s.strip_prefix('/'))
                else {
                    continue;
                };
                let Some(original) = related_tests::verify_command_for_test(test) else {
                    continue;
                };
                let node = test.qualified_name.replace('.', "::");
                let Some(command) =
                    crate::domain::python_pytest_verify_display_for(python, relative, &node, false)
                else {
                    continue;
                };
                routes.insert(
                    format!("{original} ({})", test.name),
                    Route {
                        dir: dir.clone(),
                        command,
                        name: &test.name,
                    },
                );
            }
        }
        if routes.is_empty() {
            return Vec::new();
        }
        finding
            .evidence
            .iter()
            .filter_map(|line| line.strip_prefix(PER_TEST))
            .map(|original| routes.get(original).cloned())
            .collect()
    }
}

/// The repair pass can add a cwd line and shorten selectors, but it keeps
/// the per-test lines in source order. Scope a command only when its own
/// project differs from the directory selected for this finding.
pub(super) fn apply(evidence: &mut [String], plan: Vec<Option<Route<'_>>>, cwd: Option<&str>) {
    if plan.is_empty() {
        return;
    }
    for (line, route) in evidence
        .iter_mut()
        .filter(|line| line.starts_with(PER_TEST))
        .zip(plan)
    {
        let Some(Route { dir, command, name }) = route else {
            continue;
        };
        if Some(dir.as_str()) == cwd {
            *line = format!("{PER_TEST}{command} ({name})");
        } else {
            let destination = relative_dir(cwd, &dir);
            let quoted = crate::agent::loop_commands::shell_arg_for(&destination, false);
            *line = format!("{PER_TEST}(cd -P -- {quoted} && {command}) ({name})");
        }
    }
}

/// Both directories were established as normal components below the same
/// analysis root. A leading `./` also keeps Bash from consulting CDPATH.
fn relative_dir(from: Option<&str>, to: &str) -> String {
    let mut from = Path::new(from.unwrap_or("")).components();
    let mut to = Path::new(to).components();
    while from.clone().next().is_some() && from.clone().next() == to.clone().next() {
        from.next();
        to.next();
    }
    let prefix = "../".repeat(from.count());
    let tail = to.as_path().to_string_lossy();
    format!("{}{tail}", if prefix.is_empty() { "./" } else { &prefix })
}
