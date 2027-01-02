//! #17529: a pnpm workspace whose root runs Vitest for its members.
//!
//! The usual layout of a TypeScript monorepo keeps `vitest`, the `test`
//! script and `vitest.config.*` at the root; a member has none of them. A
//! member's own test then runs from the root, by its path.
//!
//! The command names one file, so a config that leaves that file out makes
//! Vitest report no test files and exit 1. That is a failure the reader sees,
//! not a pass, so a config this reader cannot follow (`projects`, a spread, a
//! shared base) does not withhold the command. `passWithNoTests` does, and so
//! does a config that is read and leaves the file out.
//!
//! The npm route in `workspace_vitest` keeps its own, narrower rules.

use super::super::vitest_config_selection::{Selection, config_selection, selects};
use super::workspace_vitest::{
    declares_vitest, has_config, has_config_above, manifest_at, may_run_tests, plain_path,
    script_commands_words, script_names_vitest,
};
use super::*;
use crate::analysis::path_glob::path_glob_matches;

/// Runner modules other than Vitest that a test file may load.
const OTHER_RUNNER_MODULES: [&str; 9] = [
    "uvu",
    "node:test",
    "test",
    "bun:test",
    "@jest/globals",
    "@playwright/test",
    "mocha",
    "ava",
    "ubqtest",
];

/// Which runner a test file's imports name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestRunnerImport {
    Vitest,
    /// No runner module: the file uses globals.
    None,
    Other,
}

impl TestRunnerImport {
    pub(crate) fn of(tests: &[TypeScriptTest]) -> Self {
        let Some(first) = tests.first() else {
            return Self::Other;
        };
        let loads = |name: &str| {
            first
                .imports_in_file
                .iter()
                .any(|import| import.source == name)
        };
        if OTHER_RUNNER_MODULES.iter().any(|name| loads(name)) {
            Self::Other
        } else if loads("vitest") {
            Self::Vitest
        } else {
            Self::None
        }
    }

    pub(crate) fn of_file(workspace_root: &Path, path: &Path) -> Self {
        read_config_capped(workspace_root, path).map_or(Self::Other, |source| {
            Self::of(&super::super::tests_extract::extract_tests(path, &source))
        })
    }
}

pub(crate) struct PnpmRootVitest {
    discovery: PackageDiscovery,
    /// The `packages` patterns of `pnpm-workspace.yaml`, in order.
    members: Vec<String>,
    /// What the root config selects; `None` when it cannot be read.
    selection: Option<Selection>,
    /// The config turns the Vitest globals on.
    globals: bool,
    /// The config names `projects`, so a member's own config is read too.
    projects: bool,
}

impl PnpmRootVitest {
    pub(crate) fn discover(root: &Path) -> Option<Self> {
        let members =
            workspace_members(&read_config_capped(root, &root.join("pnpm-workspace.yaml")).ok()?)?;
        let manifest = manifest_at(root, root)?;
        let scripts = manifest.get("scripts")?.as_object()?;
        if !scripts
            .get("test")?
            .as_str()
            .is_some_and(script_is_plain_vitest)
            || scripts.contains_key("pretest")
            || !declares_vitest(&manifest)
            || manifest.contains_key("jest")
            || manifest
                .get("packageManager")
                .is_some_and(|pm| !pm.as_str().is_some_and(|name| name.starts_with("pnpm@")))
            || scripts.values().any(selects_another_config)
        {
            return None;
        }
        let config = root_config(root)?;
        let (selection, globals, projects) = match &config {
            Some((_, text)) if text.contains("passWithNoTests") => return None,
            Some((path, text)) => {
                let selection = config_selection(path, text);
                let globals = turns_globals_on(selection.as_ref(), text);
                (selection, globals, text.contains("projects"))
            }
            None if has_config_above(root) => return None,
            None => (Some(Selection::default()), false, false),
        };
        let discovery = resolve_package_discovery(Path::new("package.json"), root);
        (discovery.framework_hint == Some(TsFramework::Vitest)
            && discovery.runner_hint == Some(TsRunner::Pnpm)
            && discovery.limitations.is_empty())
        .then_some(Self {
            discovery,
            members,
            selection,
            globals,
            projects,
        })
    }

    /// The root's facts when they run `file`, a test of the member `local`
    /// describes. `imports` is asked last: readiness parses the file for it.
    pub(crate) fn route(
        &self,
        local: &PackageDiscovery,
        file: &Path,
        root: &Path,
        imports: impl FnOnce() -> TestRunnerImport,
    ) -> Option<&PackageDiscovery> {
        let member = local.package_root.as_deref()?;
        if local.workspace_root.as_deref() != Some(Path::new("."))
            || local.own_manifest_framework.is_some()
            || local.own_test_script_runs_file
            || !file.starts_with(member)
        {
            return None;
        }
        let name = normalized_path(member);
        let path = normalized_path(file);
        if !self.has_member(&name)
            || !plain_path(&path)
            || path
                .split('/')
                .any(|part| matches!(part, "cypress" | "dist"))
            || !selects(
                self.selection.as_ref().unwrap_or(&Selection::default()),
                &path,
            )
        {
            return None;
        }
        let dir = root.join(member);
        let manifest = manifest_at(root, &dir)?;
        let own_tests = manifest.get("scripts").is_some_and(|scripts| {
            scripts.as_object().is_none_or(|scripts| {
                scripts.iter().any(|(name, script)| {
                    name == "test" || name.starts_with("test:") || may_run_tests(script)
                })
            })
        });
        if own_tests
            || manifest.contains_key("jest")
            || detect_runner_from_lockfile(&dir, &dir).is_some()
        {
            return None;
        }
        let mut globals = self.globals;
        if has_config(&dir) {
            // Without `projects` the root run ignores the member's config.
            let in_member = normalized_path(file.strip_prefix(member).ok()?);
            let (config, text) = root_config(&dir)?.filter(|_| self.projects)?;
            if has_jest_config(&dir) || text.contains("passWithNoTests") {
                return None;
            }
            let selection = config_selection(&config, &text);
            if selection
                .as_ref()
                .is_some_and(|selection| !selects(selection, &in_member))
            {
                return None;
            }
            globals |= turns_globals_on(selection.as_ref(), &text);
        }
        match imports() {
            TestRunnerImport::Vitest => Some(&self.discovery),
            TestRunnerImport::None if globals => Some(&self.discovery),
            _ => None,
        }
    }

    fn has_member(&self, name: &str) -> bool {
        // pnpm applies the negated patterns whatever their position.
        let (excluded, included): (Vec<_>, Vec<_>) = self
            .members
            .iter()
            .partition(|pattern| pattern.starts_with('!'));
        included
            .iter()
            .any(|pattern| path_glob_matches(pattern, name))
            && !excluded
                .iter()
                .any(|pattern| path_glob_matches(&pattern[1..], name))
    }
}

/// `vitest`, `vitest run` and the like as the whole script.
fn script_is_plain_vitest(script: &str) -> bool {
    let mut commands = script_commands_words(script);
    commands
        .next()
        .is_some_and(|words| super::workspace_vitest::is_plain_vitest(&words))
        && commands.next().is_none()
}

/// Whether a root script runs Vitest with another config or another root. The
/// member's test may belong to that run.
fn selects_another_config(script: &serde_json::Value) -> bool {
    script.as_str().is_none_or(|script| {
        script_commands_words(script).any(|words| {
            script_names_vitest(&words)
                && words
                    .iter()
                    .any(|word| matches!(*word, "-c" | "--config" | "-r" | "--root" | "--dir"))
        })
    })
}

fn turns_globals_on(selection: Option<&Selection>, config: &str) -> bool {
    // Only fall back to the existing hint for opaque configs (e.g. projects).
    // In readable configs a comment or string cannot enable test globals.
    if let Some(selection) = selection {
        return selection.globals;
    }
    config
        .split_whitespace()
        .collect::<String>()
        .contains("globals:true")
}

fn has_jest_config(dir: &Path) -> bool {
    ["js", "ts", "mjs", "cjs", "mts", "cts", "json"]
        .iter()
        .any(|extension| {
            dir.join(format!("jest.config.{extension}"))
                .try_exists()
                .unwrap_or(true)
        })
}

/// The one config Vitest reads in a directory, with its text. `Some(None)` when
/// there is none; `None` when several compete or one cannot be read.
fn root_config(root: &Path) -> Option<Option<(PathBuf, String)>> {
    let present = |stem: &str| -> Vec<PathBuf> {
        ["ts", "mts", "cts", "js", "mjs", "cjs"]
            .iter()
            .map(|extension| root.join(format!("{stem}.{extension}")))
            .filter(|path| path.try_exists().unwrap_or(true))
            .collect()
    };
    if ["vitest.workspace", "vitest.projects"]
        .iter()
        .any(|stem| !present(stem).is_empty() || root.join(format!("{stem}.json")).exists())
    {
        return None;
    }
    // Vitest prefers its own config to Vite's.
    let mut found = present("vitest.config");
    if found.is_empty() {
        found = present("vite.config");
    }
    match found.as_slice() {
        [] => Some(None),
        [one] => {
            let text = read_config_capped(root, one).ok()?;
            Some(Some((one.clone(), text)))
        }
        _ => None,
    }
}

/// The `packages` list of a `pnpm-workspace.yaml`: a block list of plain or
/// quoted patterns. `None` for any other shape.
fn workspace_members(text: &str) -> Option<Vec<String>> {
    let mut lines = text.lines().map(|line| {
        // A comment starts the line or follows a space.
        let end = line
            .char_indices()
            .find(|(at, c)| *c == '#' && (*at == 0 || line[..*at].ends_with([' ', '\t'])))
            .map_or(line.len(), |(at, _)| at);
        line[..end].trim_end()
    });
    lines.by_ref().find(|line| *line == "packages:")?;
    let mut members = Vec::new();
    for line in lines {
        let item = line.trim_start();
        if item.is_empty() {
            continue;
        }
        let Some(value) = item.strip_prefix("- ") else {
            if item.len() == line.len() {
                // The next top-level key.
                break;
            }
            return None;
        };
        let value = value.trim();
        let value = ['\'', '"']
            .iter()
            .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
            .unwrap_or(value);
        let pattern = value.strip_prefix('!').unwrap_or(value);
        if pattern.is_empty()
            || !pattern.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '/' | '*' | '.' | '_' | '-' | '@')
            })
            || pattern.split('/').any(|segment| segment == "..")
        {
            return None;
        }
        members.push(value.to_string());
    }
    (!members.is_empty()).then_some(members)
}

#[cfg(test)]
mod tests;
