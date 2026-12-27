//! Settings files that name an example folder.
//!
//! A pytest path, a package mapping, a workspace member or a script entry may
//! each put the folder's code before a test, so any setting that names the
//! folder counts. Only what cannot do that is passed over: the settings of
//! linters, lists of what to leave out, dependency sets and prose.

use super::uses;

/// The files that may hold such a setting.
pub(super) const FILES: [&str; 7] = [
    "pytest.toml",
    ".pytest.toml",
    "pytest.ini",
    ".pytest.ini",
    "tox.ini",
    "pyproject.toml",
    "setup.cfg",
];

/// Tools that read code without running it.
const LINTERS: [&str; 19] = [
    "autoflake",
    "autopep8",
    "bandit",
    "basedpyright",
    "black",
    "codespell",
    "deptry",
    "flake8",
    "interrogate",
    "isort",
    "mypy",
    "pycodestyle",
    "pydocstyle",
    "pylint",
    "pyrefly",
    "pyright",
    "ruff",
    "vulture",
    "yapf",
];

/// Parts of the name of a setting that holds no code to run.
const PASSED_OVER_PARTS: [&str; 6] = [
    "exclude",
    "ignore",
    "omit",
    "norecurse",
    "dependenc",
    "description",
];

/// Whole names of such settings.
const PASSED_OVER: [&str; 14] = [
    "extras",
    "extras_require",
    "features",
    "group",
    "groups",
    "default-groups",
    "install_requires",
    "keywords",
    "readme",
    "url",
    "urls",
    "homepage",
    "documentation",
    "help",
];

/// Whether the settings file `name` holding `text` names the folder, or tells
/// pytest to run the examples of text files, which may.
pub(super) fn name_the_folder(name: &str, text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}');
    // Such doctests lie in files that this rule does not read.
    if text.contains("--doctest-glob") {
        return true;
    }
    // Most settings never use the word.
    if !is_named(text) {
        return false;
    }
    if !name.ends_with(".toml") {
        return ini_names_the_folder(text);
    }
    // What does not parse may still be read by another version of the tool.
    text.parse::<toml::Table>().map_or(true, |table| {
        table.iter().any(|(section, value)| match section.as_str() {
            "project" => ["scripts", "gui-scripts", "entry-points"]
                .iter()
                .filter_map(|entries| value.get(entries))
                .any(value_names_the_folder),
            "tool" => value.as_table().is_some_and(|tools| {
                tools.iter().any(|(tool, value)| {
                    !LINTERS.contains(&tool.as_str()) && entry_names_the_folder(tool, value)
                })
            }),
            _ => entry_names_the_folder(section, value),
        })
    })
}

fn entry_names_the_folder(key: &str, value: &toml::Value) -> bool {
    !is_passed_over(key)
        && (value_names_the_folder(value)
            // `"examples" = "shop"` maps the folder to a package.
            || (value.is_str() && is_named(key)))
}

fn value_names_the_folder(value: &toml::Value) -> bool {
    match value {
        toml::Value::String(text) => is_named(text),
        toml::Value::Array(values) => values.iter().any(value_names_the_folder),
        toml::Value::Table(entries) => entries
            .iter()
            .any(|(key, value)| entry_names_the_folder(key, value)),
        _ => false,
    }
}

fn ini_names_the_folder(text: &str) -> bool {
    let mut section_counts = true;
    let mut key_counts = true;
    text.lines().any(|line| {
        if let Some(section) = line.strip_prefix('[') {
            let section = section.split(']').next().unwrap_or_default().trim();
            let tool = section.strip_prefix("tool:").unwrap_or(section);
            section_counts = tool != "metadata"
                && !tool.split(['.', ':']).any(is_passed_over)
                && !LINTERS.contains(&tool.split(['.', ':', '-']).next().unwrap_or_default());
            key_counts = true;
            return false;
        }
        if line.trim_start().starts_with(['#', ';']) {
            return false;
        }
        // An indented line goes on with the value above it.
        if !line.starts_with([' ', '\t'])
            && let Some((key, _)) = line.split_once(['=', ':'])
        {
            key_counts = !is_passed_over(key.trim());
        }
        section_counts && key_counts && is_named(line)
    })
}

fn is_passed_over(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    PASSED_OVER.contains(&key.as_str()) || PASSED_OVER_PARTS.iter().any(|part| key.contains(part))
}

/// Whether a value names the folder, as opposed to a package such as
/// `pytest-examples` or an optional dependency set (`demo[examples]`).
fn is_named(text: &str) -> bool {
    uses(text).any(|(before, after)| {
        !before.ends_with('-')
            && !after.starts_with('-')
            && !(before.ends_with('[') && after.starts_with(']'))
    })
}
