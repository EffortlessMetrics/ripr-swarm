//! #17986: a Jest test file the project's Jest config leaves out does not
//! run, so its assertions cannot notice a change.
//!
//! `discovery::is_test_file` recognizes test files by convention. Jest runs
//! the files below its `roots` that its `testMatch` patterns match (by
//! default `**/__tests__/**` and `*.test.*` / `*.spec.*`), minus those that
//! `testPathIgnorePatterns` or `modulePathIgnorePatterns` match. A file
//! outside that selection is indexed for reach but its tests earn no credit.
//!
//! Bounded and withdraw-on-proof only. A file that imports `@jest/globals`,
//! or that loads no runner module at all, is weighed; the second form only
//! when no `package.json` or configuration file between it and the analysis
//! root names another runner. The file keeps its reading unless all of this
//! holds:
//!
//! - exactly one directory at or above the file configures Jest, by one
//!   `jest.config.*` or by the `jest` key of its `package.json`, or has a
//!   `package.json` that runs `jest` with neither (Jest's defaults), and no
//!   workspace file is named like a second Jest config;
//! - that directory's `package.json` runs `jest` in a form
//!   `runner_test_exclude::jest_script` reads as plain;
//! - the config is an object literal without a spread or a computed key.
//!   `testRegex`, `projects`, `rootDir` and any `preset` other than
//!   `ts-jest`'s refuse it. `testMatch` and `roots` are literal strings;
//! - no path segment of the file starts with `.`;
//! - no other workspace file loads the file (`WorkspaceTestLoads`).
//!
//! `testMatch` is read by `runner_test_exclude::pattern_may_match`, which
//! only ever widens a pattern. An ignore pattern is a regular expression;
//! only a literal path, optionally after `<rootDir>`, is read, and any other
//! one is passed over, which keeps the file.

use super::bounded_read::{config_regular_file_present, read_config_capped};
use super::paths::normalized_path;
use super::runner_test_exclude::{
    JEST_CONFIG_EXTENSIONS, JestScript, absolute_root_spellings, default_patterns,
    is_extra_jest_config, jest_script, literal_patterns, pattern_may_match, read_exported_config,
};
use super::setup_file_mocks::parent_dir;
use super::vitest_config_selection::names_other_runner;
use oxc_ast::ast::{ObjectExpression, ObjectPropertyKind, PropertyKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The condition text a test of an unselected file is indexed under.
const NOT_SELECTED: &str = "the Jest config does not select this file";

/// Config keys whose presence means this reader cannot bound the run.
const REFUSED_KEYS: [&str; 3] = ["testRegex", "projects", "rootDir"];
/// The keys this reader reads or refuses, for writes to the exported object.
const SELECTION_KEYS: &[&str] = &[
    "testMatch",
    "testRegex",
    "projects",
    "rootDir",
    "preset",
    "roots",
    "testPathIgnorePatterns",
    "modulePathIgnorePatterns",
];

/// What a readable config selects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    test_match: Vec<String>,
    /// `roots` relative to the config directory; `None` for the default.
    roots: Option<Vec<String>>,
    /// `testPathIgnorePatterns` and `modulePathIgnorePatterns`.
    ignored: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DirJest {
    /// No Jest config and no script that runs `jest` here.
    Silent,
    /// One readable config, or Jest's defaults, and a plain `jest` script.
    Selects(Selection),
    /// Something here this reader cannot bound.
    Refused,
}

/// Per-analysis reader: one config and manifest read per directory.
#[derive(Default)]
pub(crate) struct JestConfigSelection {
    /// Whether a workspace file is named like a second Jest config.
    extra_config: Option<bool>,
    dirs: HashMap<String, DirJest>,
    other_runners: HashMap<String, bool>,
    absolute_roots: Option<Vec<String>>,
}

impl JestConfigSelection {
    /// The withdrawal condition for the tests of `relative`
    /// (workspace-relative test file), when the one Jest config above it
    /// provably leaves the file out. `imports_jest` is false for a file that
    /// loads no runner module.
    pub(crate) fn unselected(
        &mut self,
        root: &Path,
        relative: &Path,
        sources: &HashMap<PathBuf, String>,
        imports_jest: bool,
        loads: &super::workspace_test_loads::WorkspaceTestLoads,
    ) -> Option<&'static str> {
        let file = normalized_path(relative);
        if file.split('/').any(|segment| segment.starts_with('.'))
            || *self
                .extra_config
                .get_or_insert_with(|| sources.keys().any(|file| is_extra_jest_config(file)))
        {
            return None;
        }
        let mut found: Option<(String, Selection)> = None;
        let mut directory = parent_dir(&file).to_string();
        loop {
            match self
                .dirs
                .entry(directory.clone())
                .or_insert_with_key(|directory| read_directory(root, directory))
            {
                DirJest::Silent => {}
                DirJest::Selects(selection) if found.is_none() => {
                    found = Some((directory.clone(), selection.clone()));
                }
                DirJest::Selects(_) | DirJest::Refused => return None,
            }
            if !imports_jest
                && *self
                    .other_runners
                    .entry(directory.clone())
                    .or_insert_with_key(|directory| {
                        names_other_runner(root, &root.join(directory), "jest")
                    })
            {
                return None;
            }
            if directory.is_empty() {
                break;
            }
            directory = parent_dir(&directory).to_string();
        }
        let (config_dir, selection) = found?;
        let absolute_roots = self
            .absolute_roots
            .get_or_insert_with(|| absolute_root_spellings(root));
        if may_run(&selection, &config_dir, &file, absolute_roots) {
            return None;
        }
        (!loads.loads(&file)).then_some(NOT_SELECTED)
    }
}

/// The limitation text for a test withdrawn by this pass.
pub(crate) fn why_not_actionable(file: &Path, condition: &str) -> Option<String> {
    condition.contains(NOT_SELECTED).then(|| {
        format!(
            "the recognized test file `{}` is outside what the project's Jest config runs, so its tests do not run; they are indexed for reach but their assertions earn no credit",
            normalized_path(file),
        )
    })
}

/// Whether Jest may run `file` (workspace-relative) under the config in
/// `config_dir`. `true` whenever unsure.
fn may_run(selection: &Selection, config_dir: &str, file: &str, absolute_roots: &[String]) -> bool {
    let in_root = if config_dir.is_empty() {
        file
    } else {
        let Some(rest) = file
            .strip_prefix(config_dir)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            return true;
        };
        rest
    };
    if let Some(roots) = &selection.roots
        && !roots.iter().any(|root| {
            root.is_empty()
                || in_root
                    .strip_prefix(root.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    {
        return false;
    }
    // Jest writes the absolute root into the expression as it is, so a
    // special character in it changes what the pattern matches. `~` is not
    // one; short Windows folder names such as `PROGRA~1` hold it.
    let plain_root = !absolute_roots.is_empty()
        && absolute_roots.iter().all(|root| {
            root.chars().all(|c| {
                c.is_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | ':' | ' ' | '~')
            })
        });
    if selection
        .ignored
        .iter()
        .any(|pattern| ignores(pattern, file, in_root, plain_root))
    {
        return false;
    }
    selection
        .test_match
        .iter()
        .any(|pattern| pattern_may_match(pattern, config_dir, file, absolute_roots))
}

/// Whether an ignore expression surely matches the file's absolute path. It
/// is searched for anywhere in the path; `<rootDir>` stands for the config
/// directory. The path above the workspace is never consulted, so a reading
/// does not depend on where the checkout lies.
pub(super) fn ignores(pattern: &str, file: &str, in_root: &str, plain_root: bool) -> bool {
    let anchored = pattern
        .strip_prefix('^')
        .unwrap_or(pattern)
        .strip_prefix("<rootDir>");
    let (subject, body) = match anchored {
        Some(rest) if plain_root && rest.starts_with('/') => (format!("/{in_root}"), rest),
        Some(_) => return false,
        None => (format!("/{file}"), pattern),
    };
    let Some((text, at_end)) = literal_expression(body) else {
        return false;
    };
    match (anchored.is_some(), at_end) {
        (true, true) => subject == text,
        (true, false) => subject.starts_with(&text),
        (false, true) => subject.ends_with(&text),
        (false, false) => subject.contains(&text),
    }
}

/// A text the regular expression surely matches, and whether it must end the
/// path. An unescaped `.` matches a literal `.` too. `None` for any other
/// syntax.
fn literal_expression(body: &str) -> Option<(String, bool)> {
    let (body, at_end) = match body.strip_suffix('$') {
        Some(rest) => (rest, true),
        None => (body.strip_suffix(".*").unwrap_or(body), false),
    };
    let mut text = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => text.push(chars.next().filter(|c| matches!(c, '.' | '/' | '-'))?),
            c if c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.') => text.push(c),
            _ => return None,
        }
    }
    (text.chars().any(|c| c.is_ascii_alphanumeric())).then_some((text, at_end))
}

fn read_directory(root: &Path, directory: &str) -> DirJest {
    let base = root.join(directory);
    let mut configs: Vec<Option<Selection>> = Vec::new();
    for extension in JEST_CONFIG_EXTENSIONS {
        let path = base.join(format!("jest.config.{extension}"));
        if !config_regular_file_present(root, &path) {
            continue;
        }
        let Ok(text) = read_config_capped(root, &path) else {
            return DirJest::Refused;
        };
        configs.push(if extension == "json" {
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|value| json_selection(&value))
        } else {
            js_selection(&path, &text)
        });
    }
    let manifest = base.join("package.json");
    let mut runs_jest = false;
    if config_regular_file_present(root, &manifest) {
        let Some(value) = read_config_capped(root, &manifest)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            return DirJest::Refused;
        };
        if let Some(scripts) = value.get("scripts").and_then(|value| value.as_object()) {
            for script in scripts.values() {
                match script.as_str().map(jest_script) {
                    Some(JestScript::None) => {}
                    Some(JestScript::Plain) => runs_jest = true,
                    Some(JestScript::Refused) | None => return DirJest::Refused,
                }
            }
        }
        if let Some(config) = value.get("jest") {
            configs.push(json_selection(config));
        }
    }
    match (configs.as_slice(), runs_jest) {
        ([], false) => DirJest::Silent,
        ([], true) => DirJest::Selects(Selection {
            test_match: default_patterns(),
            roots: None,
            ignored: Vec::new(),
        }),
        ([Some(selection)], true) => DirJest::Selects(selection.clone()),
        _ => DirJest::Refused,
    }
}

fn json_selection(config: &serde_json::Value) -> Option<Selection> {
    let object = config.as_object()?;
    let strings = |value: &serde_json::Value| match value {
        serde_json::Value::String(text) => Some(vec![text.clone()]),
        serde_json::Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => None,
    };
    let mut parts = Parts::default();
    for (key, value) in object {
        parts.read(key, || strings(value))?;
    }
    parts.selection()
}

/// What a JS/TS config source selects; `None` when it cannot be read.
pub(super) fn js_selection(file: &Path, source: &str) -> Option<Selection> {
    read_exported_config(file, source, SELECTION_KEYS, object_selection)
}

fn object_selection(object: &ObjectExpression<'_>) -> Option<Selection> {
    let mut parts = Parts::default();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed {
            return None;
        }
        let key = property.key.static_name()?;
        if !SELECTION_KEYS.contains(&key.as_ref()) {
            continue;
        }
        if property.kind != PropertyKind::Init || property.shorthand || property.method {
            return None;
        }
        parts.read(&key, || literal_patterns(&property.value))?;
    }
    parts.selection()
}

/// The selection keys of one config, each read at most once.
#[derive(Default)]
struct Parts {
    test_match: Option<Vec<String>>,
    roots: Option<Vec<String>>,
    ignored: Vec<String>,
}

impl Parts {
    /// `None` when the key leaves the run unbounded.
    fn read(&mut self, key: &str, value: impl FnOnce() -> Option<Vec<String>>) -> Option<()> {
        match key {
            key if REFUSED_KEYS.contains(&key) => return None,
            // ts-jest's presets set transforms only.
            "preset" => {
                let preset = value()?;
                if !preset
                    .iter()
                    .all(|name| name == "ts-jest" || name.starts_with("ts-jest/presets/"))
                {
                    return None;
                }
            }
            "testMatch" if self.test_match.is_none() => self.test_match = Some(value()?),
            "roots" if self.roots.is_none() => {
                let roots = value()?;
                self.roots = Some(
                    roots
                        .iter()
                        .map(|root| root_directory(root))
                        .collect::<Option<Vec<_>>>()?,
                );
            }
            // A pattern list this reader cannot read only leaves more files
            // in, so it proves nothing and refuses nothing.
            "testPathIgnorePatterns" | "modulePathIgnorePatterns" => {
                self.ignored.extend(value().unwrap_or_default());
            }
            "testMatch" | "roots" => return None,
            _ => {}
        }
        Some(())
    }

    fn selection(self) -> Option<Selection> {
        let test_match = self.test_match.unwrap_or_else(default_patterns);
        // A list of only negations, or an empty one, is left to Jest.
        if !test_match.iter().any(|pattern| !pattern.starts_with('!')) {
            return None;
        }
        Some(Selection {
            test_match,
            roots: self.roots,
            ignored: self.ignored,
        })
    }
}

/// A `roots` entry relative to the config directory, `""` for that directory.
fn root_directory(entry: &str) -> Option<String> {
    let rest = match entry.strip_prefix("<rootDir>") {
        Some("") => return Some(String::new()),
        Some(rest) => rest.strip_prefix('/')?,
        None => entry.strip_prefix("./").unwrap_or(entry),
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest == "." {
        return Some(String::new());
    }
    rest.split('/')
        .all(|segment| {
            !matches!(segment, "" | "." | "..")
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@'))
        })
        .then(|| rest.to_string())
}

#[cfg(test)]
mod tests;
