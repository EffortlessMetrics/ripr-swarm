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
//! #18643: a write or `settings.configure(` call counts only where loading
//! the file runs it (`import_scan::ImportFacts::django_settings`). A function
//! nothing calls on import, a method, and an `if __name__ == "__main__":`
//! suite configure nothing for an imported `__init__.py` or `conftest.py`;
//! a `conftest.py` hook (`pytest_configure`) does, and so does the guard of
//! the `manage.py` the route runs as a script.
//!
//! When the test imports `django` and none of that is present, the route
//! confidence drops to `low` and a
//! `suggested_verify_django_settings: unconfigured` line says why. A project
//! runner such as `runtests.py` is not read, and a settings module exported
//! in the user's shell cannot be seen statically, so the route keeps its
//! command but no longer claims `high`. Detection reads files only; it never
//! imports or runs project code.
//!
//! #18098: a Django project's own runner is `python manage.py test <label>`,
//! which configures settings and the test database before loading the test.
//! When the route would be `python -m unittest <label>`, the test module
//! imports `django`, and the directory the command runs from holds a
//! `manage.py` whose code imports `django` and names
//! `DJANGO_SETTINGS_MODULE`, the producer swaps the runner prefix and keeps
//! the same shell-quoted label (Django's runner takes unittest's dotted
//! labels). The route is `medium`, never `high`: the settings module, its
//! imports and the database it needs are not established statically, and a
//! project may test under a different settings module (`--settings`), which
//! is left to the user. The route gains
//! `suggested_verify_django_settings: manage_py`.

use super::import_scan;
use super::{CONFIDENCE, PER_TEST, SUGGESTED, cap_confidence, conftest_dirs};
use std::path::Path;

/// Evidence line naming why a Django route is not `high`.
pub(crate) const DJANGO_SETTINGS: &str = "suggested_verify_django_settings: ";

/// Value of [`DJANGO_SETTINGS`] for a route rewritten to `manage.py test`.
const MANAGE_PY: &str = "manage_py";
const SUGGESTED_TEST_QUALIFIED_NAME: &str = "suggested_test_qualified_name: ";

/// #18098: route a Django test module's unittest command through the
/// project's `manage.py test`. `project` is the directory the command runs
/// from, `test_file` the test module relative to it, and `foreign` the
/// per-test lines left root-relative outside a nested project.
pub(super) fn route_through_manage_py(
    project: &Path,
    test_file: Option<&Path>,
    foreign: &[usize],
    evidence: &mut Vec<String>,
) {
    let Some(suggested) = evidence
        .iter()
        .find_map(|line| line.strip_prefix(SUGGESTED))
        .map(str::to_string)
    else {
        return;
    };
    let Some(manage_test) = crate::domain::python_django_manage_test_display(&suggested) else {
        return;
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
    let imports_django = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| import_scan::scan(&text))
            .filter(|facts| facts.heads.iter().any(|head| head == "django"))
    };
    let Some(test_facts) = imports_django(&project.join(test_file)) else {
        return;
    };
    // A module (or a package `__init__.py` above it) that configures
    // settings itself already makes the unittest route run; keep it.
    if test_facts.django_settings
        || settings_configured(project, test_file.parent(), Runner::Unittest)
        // `python manage.py` runs the file as the script, so its
        // `__main__` guard counts here and nowhere else (#18643).
        || !imports_django(&project.join("manage.py"))
            .is_some_and(|facts| facts.django_settings_as_script)
    {
        return;
    }
    // Per-test lines for tests in the same module share its Django import;
    // the module label is the suggested label without the qualified name.
    let module_label = evidence
        .iter()
        .find_map(|line| line.strip_prefix(SUGGESTED_TEST_QUALIFIED_NAME))
        .and_then(|qualified| suggested.strip_suffix(&format!(".{qualified}")))
        .map(|module| format!("{module}."));
    for (index, line) in evidence.iter_mut().enumerate() {
        if let Some(command) = line.strip_prefix(SUGGESTED) {
            if command == suggested {
                *line = format!("{SUGGESTED}{manage_test}");
            }
        } else if let Some(command) = line.strip_prefix(PER_TEST)
            && !foreign.contains(&index)
            && module_label
                .as_deref()
                .is_some_and(|module| command.starts_with(module))
            && let Some(rewritten) = crate::domain::python_django_manage_test_display(command)
        {
            *line = format!("{PER_TEST}{rewritten}");
        }
    }
    cap_confidence(evidence, "medium");
    let at = evidence
        .iter()
        .position(|line| line.starts_with(CONFIDENCE))
        .map_or(evidence.len(), |at| at + 1);
    evidence.insert(at, format!("{DJANGO_SETTINGS}{MANAGE_PY}"));
}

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
    let Some(facts) = std::fs::read_to_string(project.join(test_file))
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
    // #18643: a package `__init__.py` is imported; pytest also calls a
    // `conftest.py`'s `pytest_*` hook functions.
    let module_configures = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| import_scan::scan(&text))
            .is_some_and(|facts| match runner {
                Runner::Unittest => facts.django_settings,
                Runner::Pytest => facts.django_settings_as_conftest,
            })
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
        .filter_map(|file| std::fs::read_to_string(project.join(file)).ok())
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
