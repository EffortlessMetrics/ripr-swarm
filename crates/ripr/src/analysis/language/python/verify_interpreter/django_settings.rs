//! Django settings for the Python verify route (#17400).
//!
//! A test module that imports `django` fails before any test runs
//! (`ImproperlyConfigured: settings are not configured`) unless something
//! names the settings module for the run. The printed command is a plain
//! `python -m unittest ...` or `python -m pytest ...`, so a route is only as
//! good as the static evidence that settings get configured for it:
//!
//! - `python -m unittest` imports the test module and the package
//!   `__init__.py` files above it; one of them must set
//!   `DJANGO_SETTINGS_MODULE` or call `settings.configure(...)`.
//! - `python -m pytest` also reads the pytest configuration at the project
//!   directory (pytest-django's `DJANGO_SETTINGS_MODULE` or `--ds`) and the
//!   `conftest.py` files on the way to the test.
//!
//! When the test imports `django` and none of that is present, the route
//! confidence drops to `low` and a
//! `suggested_verify_django_settings: unconfigured` line says why. A project
//! runner such as `runtests.py` is not read, and a settings module exported
//! in the user's shell cannot be seen statically, so the route keeps its
//! command but no longer claims `high`. Detection reads files only; it never
//! imports or runs project code.

use super::import_scan;
use super::{CONFIDENCE, SUGGESTED, cap_confidence, conftest_dirs};
use std::path::Path;

/// Evidence line naming why a Django route is not `high`.
pub(crate) const DJANGO_SETTINGS: &str = "suggested_verify_django_settings: ";

/// Which runner the suggested command names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Runner {
    Pytest,
    Unittest,
}

/// Cap the route of one finding whose test module imports `django` without
/// static settings configuration. `project` is the directory the command
/// runs from and `test_file` the test module relative to it.
pub(super) fn cap_unconfigured_django(
    project: &Path,
    test_file: Option<&Path>,
    evidence: &mut Vec<String>,
) {
    let runner = match evidence
        .iter()
        .find_map(|line| line.strip_prefix(SUGGESTED))
    {
        Some(command) if command.contains(" -m pytest ") => Runner::Pytest,
        Some(command) if command.contains(" -m unittest ") => Runner::Unittest,
        _ => return,
    };
    if !evidence.iter().any(|line| line.starts_with(CONFIDENCE))
        || evidence
            .iter()
            .any(|line| line.starts_with(DJANGO_SETTINGS))
    {
        return;
    }
    let Some(test_file) = test_file else {
        return;
    };
    // An unreadable or untokenizable module gives no Django fact; the other
    // route checks own that case.
    let Some(facts) = crate::bounded_input::read_repository_artifact(project.join(test_file))
        .ok()
        .and_then(|text| import_scan::scan(&text))
    else {
        return;
    };
    if !facts.heads.iter().any(|head| head == "django") || facts.django_settings {
        return;
    }
    if settings_configured(project, test_file.parent(), runner) {
        return;
    }
    cap_confidence(evidence, "low");
    let at = evidence
        .iter()
        .position(|line| line.starts_with(CONFIDENCE))
        .map_or(evidence.len(), |at| at + 1);
    evidence.insert(at, format!("{DJANGO_SETTINGS}unconfigured"));
}

/// Whether a module the runner loads before the test, or pytest's own
/// configuration, statically configures Django settings.
fn settings_configured(project: &Path, test_dir: Option<&Path>, runner: Runner) -> bool {
    let dirs = conftest_dirs(project, test_dir);
    let module_configures = |path: &Path| {
        crate::bounded_input::read_repository_artifact(path)
            .ok()
            .and_then(|text| import_scan::scan(&text))
            .is_some_and(|facts| facts.django_settings)
    };
    match runner {
        // The project directory itself is not a package the dotted module
        // name imports; the directories below it are.
        Runner::Unittest => dirs
            .iter()
            .skip(1)
            .any(|dir| module_configures(&dir.join("__init__.py"))),
        Runner::Pytest => {
            pytest_config_names_settings(project)
                || dirs
                    .iter()
                    .any(|dir| module_configures(&dir.join("conftest.py")))
        }
    }
}

/// A pytest configuration file at `project` whose pytest section sets
/// pytest-django's `DJANGO_SETTINGS_MODULE` or passes `--ds`. Other sections
/// (a tox `setenv`, a flake8 block) do not apply to the printed command.
fn pytest_config_names_settings(project: &Path) -> bool {
    ["pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini"]
        .iter()
        .filter_map(|file| crate::bounded_input::read_repository_artifact(project.join(file)).ok())
        .any(|text| pytest_section_names_settings(&text))
}

pub(super) fn pytest_section_names_settings(text: &str) -> bool {
    let mut in_pytest = false;
    text.lines().any(|line| {
        let line = line.split(['#', ';']).next().unwrap_or_default().trim();
        if line.starts_with('[') {
            in_pytest = matches!(
                line,
                "[pytest]" | "[tool:pytest]" | "[tool.pytest.ini_options]"
            );
            return false;
        }
        if !in_pytest {
            return false;
        }
        let key = line.split('=').next().unwrap_or_default().trim();
        key == "DJANGO_SETTINGS_MODULE"
            || line
                .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']'))
                .any(|token| token == "--ds" || token.starts_with("--ds="))
    })
}
