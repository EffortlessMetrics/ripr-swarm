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
            || scripts
                .iter()
                .any(|(name, script)| name != "test" && changes_root_test_setup(script))
            || has_config_above(root)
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
            // Typings such as `@types/node` set `framework_hint` but are
            // not a runner of the member's own.
            || local.own_manifest_framework.is_some()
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
                scripts.iter().any(|(name, script)| {
                    name == "test" || name.starts_with("test:") || may_run_tests(script)
                })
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

/// Command names that run tests. A name ending in `-runner` also counts.
const TEST_RUNNERS: &[&str] = &[
    "vitest",
    "jest",
    "mocha",
    "ava",
    "tap",
    "tape",
    "ts-mocha",
    "qunit",
    "react-scripts",
    "vue-cli-service",
    "uvu",
    "jasmine",
    "karma",
    "playwright",
    "cypress",
    "wdio",
    "wtr",
    "ng",
    "bun",
    "deno",
];

/// The commands of a shell script, each as its words. Surrounding quotes are
/// dropped, so a quoted or nested command still shows its words.
fn script_commands_words(script: &str) -> impl Iterator<Item = Vec<&str>> {
    script.split(['&', '|', ';', '\n']).map(|command| {
        command
            .split(|c: char| c.is_whitespace() || matches!(c, '=' | '<' | '>'))
            .map(|word| word.trim_matches(['\'', '"', '`', '(', ')', '$']))
            .filter(|word| !word.is_empty())
            .collect()
    })
}

/// Whether one whole word names a test runner. A file name that merely
/// contains one, such as `tsconfig.vitest.json`, does not.
fn names_test_runner(word: &str) -> bool {
    if word == "--test" {
        return true;
    }
    if word.starts_with('-') {
        return false;
    }
    if word.ends_with("-runner") {
        return true;
    }
    // `node_modules/.bin/jest` and `node_modules/jest/bin/jest.js`.
    let name = match word.rsplit_once("node_modules/") {
        Some((_, installed)) => installed
            .strip_prefix(".bin/")
            .unwrap_or(installed)
            .split('/')
            .next()
            .unwrap_or(installed)
            .trim_start_matches('@'),
        None => word,
    };
    // `npx jest@29`.
    TEST_RUNNERS.contains(&name.split('@').next().unwrap_or(name))
}

/// Whether one command names a test runner anywhere, so that wrappers such as
/// `concurrently 'mocha'` count. The command word may also be a path.
fn runs_tests(words: &[&str]) -> bool {
    words.iter().any(|word| names_test_runner(word))
        || words
            .first()
            .and_then(|command| command.rsplit('/').next())
            .is_some_and(names_test_runner)
}

/// Vitest itself with arguments that leave its configuration alone.
fn is_plain_vitest(mut words: &[&str]) -> bool {
    let launchers: [&[&str]; 7] = [
        &["npx", "--no-install"],
        &["npx"],
        &["npm", "exec", "--"],
        &["npm", "exec"],
        &["pnpm", "exec"],
        &["pnpm"],
        &["yarn"],
    ];
    if let Some(rest) = launchers
        .iter()
        .find_map(|launcher| words.strip_prefix(*launcher))
    {
        words = rest;
    }
    let Some((command, args)) = words.split_first() else {
        return false;
    };
    if !matches!(
        command.strip_prefix("./").unwrap_or(command),
        "vitest" | "node_modules/.bin/vitest"
    ) {
        return false;
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "run" | "watch" | "--run" | "--watch" | "--coverage" | "--ui" => {}
            "--reporter" if args.next().is_some_and(|v| !v.starts_with('-')) => {}
            _ => return false,
        }
    }
    true
}

/// Whether a member script, under any name, may run tests. A value that is not
/// a string is not understood.
fn may_run_tests(script: &serde_json::Value) -> bool {
    script
        .as_str()
        .is_none_or(|script| script_commands_words(script).any(|words| runs_tests(&words)))
}

/// Whether a root script may run tests some other way than the stock Vitest
/// setup. A value that is not a string is not understood.
fn changes_root_test_setup(script: &serde_json::Value) -> bool {
    script.as_str().is_none_or(|script| {
        script_commands_words(script).any(|words| {
            reruns_test_script_with_args(&words) || runs_tests(&words) && !is_plain_vitest(&words)
        })
    })
}

/// Whether one command re-invokes a `test` or `test:*` package script with
/// anything after the name, which can select another config or suite. Without
/// arguments the target script is judged on its own.
fn reruns_test_script_with_args(words: &[&str]) -> bool {
    let mut words = words.iter();
    words.any(|word| matches!(word.rsplit('/').next(), Some("npm" | "pnpm" | "yarn")))
        && words.any(|word| matches!(*word, "test" | "t" | "tst") || word.starts_with("test:"))
        && words.next().is_some()
}

/// Vitest also searches parent directories for a config. An unknown
/// repository boundary refuses.
fn has_config_above(root: &Path) -> bool {
    crate::analysis::language::typescript::committed_snapshot::directories_above_root(root, 16)
        .is_none_or(|above| above.iter().any(|dir| has_config(dir)))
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
    let name = normalized_path(file);
    plain_path(&name)
        // Vitest 3 and earlier exclude these directories by default.
        && !name.split('/').any(|part| matches!(part, "cypress" | "dist"))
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
