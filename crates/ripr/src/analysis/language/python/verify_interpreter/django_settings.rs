//! Django settings for the Python verify route (#17400).
//!
//! A test module that imports `django` fails before any test runs
//! (`ImproperlyConfigured: settings are not configured`) unless something
//! names the settings module for the run. The printed command is a plain
//! `python -m unittest ...` or `python -m pytest ...`, so a route is only as
//! good as the static evidence that settings get configured for it:
//!
//! - `python -m unittest` imports the test module and the package
//!   `__init__.py` files above it; one of them must write
//!   `DJANGO_SETTINGS_MODULE` into the environment or call
//!   `settings.configure(...)`, and one of them must call `django.setup()`
//!   to load the installed apps (#17837).
//! - `python -m pytest` also reads the one pytest configuration file pytest
//!   selects (pytest-django's `DJANGO_SETTINGS_MODULE` or `--ds`) and the
//!   `conftest.py` files on the way to the test; pytest-django sets Django
//!   up itself.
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
    let Some(facts) = scan_file(&project.join(test_file)) else {
        return;
    };
    if !facts.heads.iter().any(|head| head == "django") {
        return;
    }
    if settings_configured(project, test_file.parent(), runner, &facts) {
        return;
    }
    cap_confidence(evidence, "low");
    let at = evidence
        .iter()
        .position(|line| line.starts_with(CONFIDENCE))
        .map_or(evidence.len(), |at| at + 1);
    evidence.insert(at, format!("{DJANGO_SETTINGS}unconfigured"));
}

fn scan_file(path: &Path) -> Option<import_scan::ImportFacts> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| import_scan::scan(&text))
}

/// Whether the modules the runner loads before the test, or pytest's own
/// configuration, statically configure Django for the run.
///
/// - `python -m unittest` loads only the test module and the package
///   `__init__.py` files above it. Naming the settings module is not enough
///   there: nothing loads the installed apps, so a test that touches models
///   fails with `AppRegistryNotReady` unless one of those modules also calls
///   `django.setup()` (#17837).
/// - `python -m pytest` with pytest-django sets Django up itself once the
///   settings are named by the test module, a `conftest.py` it loads, or the
///   one configuration file pytest selects.
fn settings_configured(
    project: &Path,
    test_dir: Option<&Path>,
    runner: Runner,
    test_facts: &import_scan::ImportFacts,
) -> bool {
    let dirs = conftest_dirs(project, test_dir);
    match runner {
        // The project directory itself is not a package the dotted module
        // name imports; the directories below it are.
        Runner::Unittest => {
            let packages: Vec<_> = dirs
                .iter()
                .skip(1)
                .filter_map(|dir| scan_file(&dir.join("__init__.py")))
                .collect();
            let loaded = || std::iter::once(test_facts).chain(packages.iter());
            loaded().any(|facts| facts.django_settings) && loaded().any(|facts| facts.django_setup)
        }
        Runner::Pytest => {
            test_facts.django_settings
                || pytest_config_names_settings(&dirs)
                || dirs.iter().any(|dir| {
                    scan_file(&dir.join("conftest.py")).is_some_and(|facts| facts.django_settings)
                })
        }
    }
}

/// Whether the one configuration file pytest selects for the printed
/// command sets pytest-django's `DJANGO_SETTINGS_MODULE` or passes `--ds`
/// (#17837). pytest never merges candidates: from the test's directory
/// upwards, the first directory holding a matching file decides, and within
/// it `pytest.toml`, `.pytest.toml`, `pytest.ini` and `.pytest.ini` always
/// match (even empty), then `pyproject.toml` with a `[tool.pytest]` or
/// `[tool.pytest.ini_options]` table, `tox.ini` with `[pytest]`, and
/// `setup.cfg` with `[tool:pytest]`. A settings entry in a file pytest
/// does not select applies to nothing. A file above the project directory
/// is not read, so the route stays capped.
fn pytest_config_names_settings(dirs: &[std::path::PathBuf]) -> bool {
    for dir in dirs.iter().rev() {
        if let Some(text) = selected_pytest_config(dir) {
            return pytest_section_names_settings(&text);
        }
    }
    false
}

/// The text of the configuration file pytest selects in `dir`, if any.
fn selected_pytest_config(dir: &Path) -> Option<String> {
    const ALWAYS: [&str; 4] = ["pytest.toml", ".pytest.toml", "pytest.ini", ".pytest.ini"];
    const SECTIONED: [(&str, &[&str]); 3] = [
        (
            "pyproject.toml",
            &["[tool.pytest]", "[tool.pytest.ini_options]"],
        ),
        ("tox.ini", &["[pytest]"]),
        ("setup.cfg", &["[tool:pytest]"]),
    ];
    if let Some(text) = ALWAYS
        .iter()
        .find_map(|file| std::fs::read_to_string(dir.join(file)).ok())
    {
        return Some(text);
    }
    SECTIONED.iter().find_map(|(file, headers)| {
        std::fs::read_to_string(dir.join(file)).ok().filter(|text| {
            text.lines()
                .any(|line| headers.contains(&section_header(line)))
        })
    })
}

/// A line's `[section]` header with comments and surrounding space removed.
fn section_header(line: &str) -> &str {
    line.split(['#', ';']).next().unwrap_or_default().trim()
}

pub(super) fn pytest_section_names_settings(text: &str) -> bool {
    let mut in_pytest = false;
    text.lines().any(|line| {
        let line = section_header(line);
        if line.starts_with('[') {
            in_pytest = matches!(
                line,
                "[pytest]" | "[tool:pytest]" | "[tool.pytest]" | "[tool.pytest.ini_options]"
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
