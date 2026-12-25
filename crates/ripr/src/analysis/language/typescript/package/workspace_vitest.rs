//! #17529: a private npm workspace can collect a member's tests directly
//! from the root. Package membership and the root runner are independent
//! facts. Neither permits replacing a member's own route.

use super::*;
use std::collections::BTreeSet;

pub(crate) struct WorkspaceVitest {
    discovery: PackageDiscovery,
    members: Vec<String>,
}

impl WorkspaceVitest {
    /// Only the stock npm/Vitest route. A custom config can exclude the
    /// member entirely, even when the CLI is given its exact test path.
    pub(crate) fn discover(root: &Path) -> Option<Self> {
        if !root.join("package-lock.json").is_file() {
            return None;
        }
        let manifest = manifest_at(root, root)?;
        let entries = manifest.get("workspaces")?.as_array()?;
        let members = entries
            .iter()
            .map(|entry| {
                let pattern = entry.as_str()?;
                plain_path(pattern.strip_suffix("/*").unwrap_or(pattern))
                    .then(|| pattern.to_owned())
            })
            .collect::<Option<Vec<_>>>()?;
        let scripts = manifest.get("scripts")?.as_object()?;
        if members.is_empty()
            || !manifest.get("private")?.as_bool()?
            || !matches!(scripts.get("test")?.as_str()?, "vitest" | "vitest run")
            || scripts.contains_key("pretest")
            || scripts.contains_key("posttest")
            || !["dependencies", "devDependencies"].iter().any(|section| {
                manifest
                    .get(*section)
                    .and_then(|deps| deps.get("vitest"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| !v.is_empty() && !v.contains(':'))
            })
            || manifest
                .get("packageManager")
                .is_some_and(|pm| !pm.as_str().is_some_and(|name| name.starts_with("npm@")))
            || manifest.contains_key("jest")
            || root.join("pnpm-workspace.yaml").exists()
            || has_config(root)
        {
            return None;
        }
        let discovery = resolve_package_discovery(Path::new("package.json"), root);
        (discovery.framework_hint == Some(TsFramework::Vitest)
            && discovery.runner_hint == Some(TsRunner::Npm)
            && discovery.limitations.is_empty())
        .then_some(Self { discovery, members })
    }

    /// Ask about the registration last: readiness needs a parse only for
    /// otherwise eligible files. Diff analysis reuses its existing extraction.
    pub(crate) fn route(
        &self,
        local: &PackageDiscovery,
        file: &Path,
        root: &Path,
        registered: impl FnOnce() -> bool,
    ) -> Option<&PackageDiscovery> {
        let member = local.package_root.as_deref()?;
        if local.workspace_root.as_deref() != Some(Path::new("."))
            || local.framework_hint.is_some()
            || local.own_config_framework.is_some()
            || local.own_test_script_runs_file
            || !file.starts_with(member)
            || !default_vitest_file(file)
        {
            return None;
        }
        let name = normalized_path(member);
        if !self.members.iter().any(|pattern| {
            pattern == &name
                || pattern.strip_suffix("/*").is_some_and(|prefix| {
                    name.rsplit_once('/').is_some_and(|(dir, _)| prefix == dir)
                })
        }) {
            return None;
        }
        let dir = root.join(member);
        let manifest = manifest_at(root, &dir)?;
        if manifest.get("scripts").is_some_and(|scripts| {
            scripts.as_object().is_none_or(|scripts| {
                scripts
                    .keys()
                    .any(|name| name == "test" || name.starts_with("test:"))
            })
        }) || manifest.contains_key("packageManager")
            || manifest.contains_key("jest")
            || detect_runner_from_lockfile(&dir, &dir).is_some()
            || has_config(&dir)
            || !registered()
        {
            return None;
        }
        Some(&self.discovery)
    }
}

fn manifest_at(root: &Path, dir: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = read_config_capped(root, &dir.join("package.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn has_config(dir: &Path) -> bool {
    [
        "vitest.config",
        "vitest.workspace",
        "vite.config",
        "jest.config",
    ]
    .iter()
    .any(|stem| {
        ["js", "ts", "mjs", "mts", "cjs", "cts", "json"]
            .iter()
            .any(|extension| {
                dir.join(format!("{stem}.{extension}"))
                    .try_exists()
                    .unwrap_or(true)
            })
    })
}

/// Only literals and one trailing slash-star are understood. A negation,
/// recursive glob or other unsupported syntax invalidates the whole list.
fn plain_path(name: &str) -> bool {
    name.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with(['.', '-'])
            && part != "node_modules"
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    })
}

fn default_vitest_file(file: &Path) -> bool {
    plain_path(&normalized_path(file))
        && matches!(file.extension().and_then(|x| x.to_str()), Some("ts" | "js"))
        && file
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem.ends_with(".test") || stem.ends_with(".spec"))
}

/// Match the actual test declaration to a runtime Vitest binding. A
/// different test in the same file or a commented import cannot opt it in.
pub(crate) fn direct_vitest_lines(source: &str, tests: &[TypeScriptTest]) -> BTreeSet<usize> {
    let Some(first) = tests.first() else {
        return BTreeSet::new();
    };
    let imports = &first.imports_in_file;
    if !imports.iter().any(|i| i.source == "vitest")
        || imports.iter().any(|i| {
            matches!(
                i.source.as_str(),
                "node:test" | "bun:test" | "@jest/globals" | "mocha" | "ava"
            )
        })
    {
        return BTreeSet::new();
    }
    // A line-only related-test position cannot distinguish two runners
    // registering suites on the same line.
    let mut seen = BTreeSet::new();
    let ambiguous: BTreeSet<_> = tests
        .iter()
        .filter_map(|test| (!seen.insert(test.line)).then_some(test.line))
        .collect();
    let lines: Vec<_> = source.lines().collect();
    tests
        .iter()
        .filter_map(|test| {
            if ambiguous.contains(&test.line)
                || !test.describe_names.is_empty()
                || test.conditional_registration.is_some()
            {
                return None;
            }
            let line = lines.get(test.line.checked_sub(1)?)?.trim_start();
            let (name, _) = line.split_once('(')?;
            // Whitespace is harmless. Keep modifiers such as test.only out of the root fallback.
            let name = name.trim_end();
            (matches!(name, "it" | "test")
                && imports.iter().any(|i| {
                    i.source == "vitest" && i.local == name && i.imported.as_deref() == Some(name)
                }))
            .then_some(test.line)
        })
        .collect()
}

pub(crate) fn file_has_direct_vitest(workspace_root: &Path, path: &Path) -> bool {
    let Ok(source) = read_config_capped(workspace_root, path) else {
        return false;
    };
    source.contains("vitest")
        && !direct_vitest_lines(
            &source,
            &super::super::tests_extract::extract_tests(path, &source),
        )
        .is_empty()
}
