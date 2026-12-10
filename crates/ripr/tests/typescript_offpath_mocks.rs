//! A related test file's module mock limits a changed owner only when the
//! mocked module is on the owner's path (#17574, RIPR-SPEC-0243 "Static
//! limits").
//!
//! The owner `isRemote` is reached by its own unmocked test and, through
//! `remoteCount` in `view.ts`, by `view.test.ts`, which mocks a module. A mock
//! of a module the owner neither imports nor is imported by (`./store`, a
//! data source `view.ts` reads) leaves the finding with its own reason; a
//! mock of the owner's dependency, of a module that dependency imports, of
//! a module that imports the owner, or one the adapter cannot place
//! keeps the `mocked_module` limit. Every case runs `ripr check`, the
//! production path, on a workspace on disk.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// What the cases read from the `isRemote` finding.
#[derive(Debug)]
struct OwnerFinding {
    class: String,
    static_limit: Option<String>,
    actionability: String,
    evidence: Vec<String>,
}

const OWNER_FILE: &str = "src/filter.ts";
const CHANGED_LINE: usize = 3;
const OLD_LINE: &str = "  return kind === \"remote\";";

/// The owner file: line 3 is the changed line, which calls nothing imported.
const FILTER: &str = "import { normalize } from \"./kinds\";\nfunction isRemote(kind: string): boolean {\n  return kind === \"hybrid\";\n}\n\nexport function filterRemote(kinds: string[]): string[] {\n  return kinds.map(normalize).filter(isRemote);\n}\n";
const KINDS: &str = "import { trimmed } from \"./labels\";\nexport function normalize(kind: string): string {\n  return trimmed(kind).toLowerCase();\n}\n";
const LABELS: &str = "export function trimmed(text: string): string {\n  return text.trim();\n}\n";
const STORE: &str =
    "export function loadKinds(): string[] {\n  return [\"remote\", \"onsite\"];\n}\n";
const VIEW: &str = "import { filterRemote } from \"./filter\";\nimport { loadKinds } from \"./store\";\nexport function remoteCount(): number {\n  return filterRemote(loadKinds()).length;\n}\n";
/// Imports the owner's module; no test imports it.
const PANEL: &str = "import { filterRemote } from \"./filter\";\nexport function panelKinds(kinds: string[]): string {\n  return filterRemote(kinds).join(\", \");\n}\n";
const FILTER_TEST: &str = "import { expect, test } from \"vitest\";\nimport { filterRemote } from \"./filter\";\n\ntest(\"keeps only remote kinds\", () => {\n  expect(filterRemote([\"remote\", \"onsite\"])).toEqual([\"remote\"]);\n});\n";

/// `view.test.ts` with `mock` as its one mock call (or none).
fn view_test(mock: Option<&str>) -> String {
    let mock_line = mock.map_or(String::new(), |specifier| {
        format!("vi.mock(\"{specifier}\", () => ({{ loadKinds: () => [\"remote\", \"remote\", \"onsite\"] }}));\n\n")
    });
    format!(
        "import {{ expect, test, vi }} from \"vitest\";\nimport {{ remoteCount }} from \"./view\";\n\n{mock_line}test(\"counts remote kinds from the store\", () => {{\n  expect(remoteCount()).toBe(2);\n}});\n"
    )
}

/// Runs the check over the workspace with `view.test.ts` mocking `mock`.
fn owner_finding(label: &str, mock: Option<&str>) -> Result<OwnerFinding, String> {
    owner_finding_with(label, mock, &[])
}

/// [`owner_finding`] with `overrides` replacing or adding workspace files.
fn owner_finding_with(
    label: &str,
    mock: Option<&str>,
    overrides: &[(&str, &str)],
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-offpath-mock-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{ \"name\": \"repro\", \"private\": true, \"devDependencies\": { \"vitest\": \"^3.0.0\" } }\n",
    )?;
    let view_test = view_test(mock);
    for (path, contents) in [
        (OWNER_FILE, FILTER),
        ("src/kinds.ts", KINDS),
        ("src/labels.ts", LABELS),
        ("src/store.ts", STORE),
        ("src/view.ts", VIEW),
        ("src/panel.ts", PANEL),
        ("src/filter.test.ts", FILTER_TEST),
        ("src/view.test.ts", view_test.as_str()),
    ] {
        write_file(root, path, contents)?;
    }
    for (path, contents) in overrides {
        write_file(root, path, contents)?;
    }
    let lines: Vec<&str> = FILTER.lines().collect();
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == CHANGED_LINE {
            body.push_str(&format!("-{OLD_LINE}\n+{text}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{OWNER_FILE} b/{OWNER_FILE}\n--- a/{OWNER_FILE}\n+++ b/{OWNER_FILE}\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with("::isRemote"))
        })
        .ok_or_else(|| format!("{label}: expected an `isRemote` finding in {findings:?}"))?;
    // Both test files must be related, so the mock is in the owner's mock set.
    let related: Vec<&str> = finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["file"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if !related.contains(&"src/view.test.ts") || !related.contains(&"src/filter.test.ts") {
        return Err(format!(
            "{label}: both test files must relate, got {related:?}"
        ));
    }
    Ok(OwnerFinding {
        class: finding["classification"]
            .as_str()
            .ok_or_else(|| format!("{label}: finding has no classification"))?
            .to_string(),
        static_limit: finding["static_limit_kind"].as_str().map(str::to_string),
        actionability: finding["preview_actionability"]["actionability_category"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        evidence: finding["evidence"]
            .as_array()
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

fn assert_keeps_the_limit(label: &str, mock: &str) -> Result<(), String> {
    let finding = owner_finding(label, Some(mock))?;
    if finding.static_limit.as_deref() != Some("mocked_module")
        || finding.actionability != "mocked_module"
    {
        return Err(format!(
            "{label}: a mock of `{mock}` must keep the mocked_module limit, got {finding:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_mock_of_a_module_off_the_owner_path_keeps_the_findings_own_reason() -> Result<(), String> {
    let unmocked = owner_finding("unmocked", None)?;
    let mocked = owner_finding("offpath", Some("./store"))?;
    if unmocked.static_limit.is_some() {
        return Err(format!(
            "twin without a mock has a static limit: {unmocked:?}"
        ));
    }
    if mocked.static_limit.is_some()
        || mocked.actionability != unmocked.actionability
        || mocked.class != unmocked.class
        || mocked
            .evidence
            .iter()
            .any(|line| line.contains("mocked_module") || line.contains("mock_only_observer"))
    {
        return Err(format!(
            "a mock of `./store` (off the owner path) must leave the finding as without it: {unmocked:?} vs {mocked:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_mock_of_the_owners_dependency_keeps_the_limit() -> Result<(), String> {
    assert_keeps_the_limit("dependency", "./kinds")
}

#[test]
fn a_mock_of_a_transitive_dependency_keeps_the_limit() -> Result<(), String> {
    assert_keeps_the_limit("transitive", "./labels")
}

#[test]
fn a_mock_of_a_module_that_imports_the_owner_keeps_the_limit() -> Result<(), String> {
    // `./panel` imports the owner's module, so a mock of it may stand in for
    // a route to the owner.
    assert_keeps_the_limit("importer", "./panel")
}

#[test]
fn a_package_or_unresolved_alias_mock_keeps_the_limit() -> Result<(), String> {
    assert_keeps_the_limit("package", "axios")?;
    assert_keeps_the_limit("alias", "@/lib/store")
}

#[test]
fn a_mock_a_computed_load_on_the_owner_path_may_reach_keeps_the_limit() -> Result<(), String> {
    // `labels.ts`, on the owner's path, loads a handler through a template
    // specifier the text cannot resolve, so a mock of any handler may stand
    // in for code the owner runs.
    const LABELS_COMPUTED: &str = "export function trimmed(text: string): string {\n  const kind = text.trim();\n  const handler = require(`./handlers/${kind}`);\n  return handler.label;\n}\n";
    const HANDLER: &str = "export const label = \"remote\";\n";
    let finding = owner_finding_with(
        "computed",
        Some("./handlers/remote"),
        &[
            ("src/labels.ts", LABELS_COMPUTED),
            ("src/handlers/remote.ts", HANDLER),
        ],
    )?;
    if finding.static_limit.as_deref() != Some("mocked_module")
        || finding.actionability != "mocked_module"
    {
        return Err(format!(
            "a mock a computed load on the owner path may reach must keep the mocked_module limit, got {finding:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_mock_of_a_module_the_owner_imports_through_a_bundler_alias_keeps_the_limit()
-> Result<(), String> {
    // `kinds.ts` imports the store through `@app/store`, a Vite or Jest alias
    // that tsconfig does not carry. The specifier's last segment names the
    // mocked module, so the walk cannot rule the store off the owner's path.
    // The tsconfig `paths` are read, so the walk would otherwise take
    // `@app/store` for a package.
    const TSCONFIG: &str =
        "{ \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"src/*\"] } } }\n";
    const KINDS_ALIASED: &str = "import { trimmed } from \"./labels\";\nimport { loadKinds } from \"@app/store\";\nexport function normalize(kind: string): string {\n  return loadKinds().includes(kind) ? trimmed(kind).toLowerCase() : kind;\n}\n";
    let finding = owner_finding_with(
        "bundler-alias",
        Some("./store"),
        &[("src/kinds.ts", KINDS_ALIASED), ("tsconfig.json", TSCONFIG)],
    )?;
    if finding.static_limit.as_deref() != Some("mocked_module")
        || finding.actionability != "mocked_module"
    {
        return Err(format!(
            "a mock of a module the owner path imports through an unmodelled alias must keep the mocked_module limit, got {finding:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_mock_a_glob_load_on_the_owner_path_may_reach_keeps_the_limit() -> Result<(), String> {
    // `labels.ts`, on the owner's path, loads every handler through a glob.
    const LABELS_GLOB: &str = "const handlers = import.meta.glob(\"./handlers/*.ts\", { eager: true });\nexport function trimmed(text: string): string {\n  return Object.keys(handlers).length > 0 ? text.trim() : text;\n}\n";
    const HANDLER: &str = "export const label = \"remote\";\n";
    let finding = owner_finding_with(
        "glob",
        Some("./handlers/remote"),
        &[
            ("src/labels.ts", LABELS_GLOB),
            ("src/handlers/remote.ts", HANDLER),
        ],
    )?;
    if finding.static_limit.as_deref() != Some("mocked_module")
        || finding.actionability != "mocked_module"
    {
        return Err(format!(
            "a mock a glob load on the owner path may reach must keep the mocked_module limit, got {finding:?}"
        ));
    }
    Ok(())
}

/// tsconfig `paths` that carry only `@/*`, so the walk models aliases.
const TSCONFIG_AT_ONLY: &str =
    "{ \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"src/*\"] } } }\n";

/// `kinds.ts` reading the store through bare `specifier`.
fn kinds_importing(specifier: &str) -> String {
    format!(
        "import {{ trimmed }} from \"./labels\";\nimport {{ loadKinds }} from \"{specifier}\";\nexport function normalize(kind: string): string {{\n  return loadKinds().includes(kind) ? trimmed(kind).toLowerCase() : kind;\n}}\n"
    )
}

#[test]
fn a_mock_reached_through_an_undeclared_bare_alias_keeps_the_limit() -> Result<(), String> {
    // `datastore` and `@data` are Vite `resolve.alias` keys for `src/store`
    // (#19022). Neither is a declared package nor ends in `store`, so only
    // the manifest check can tell they may be workspace code.
    for specifier in ["datastore", "@data"] {
        let kinds = kinds_importing(specifier);
        let finding = owner_finding_with(
            specifier,
            Some("./store"),
            &[
                ("src/kinds.ts", kinds.as_str()),
                ("tsconfig.json", TSCONFIG_AT_ONLY),
                (
                    "vite.config.ts",
                    "export default { resolve: { alias: { datastore: \"/src/store\", \"@data\": \"/src/store\" } } };\n",
                ),
            ],
        )?;
        if finding.static_limit.as_deref() != Some("mocked_module")
            || finding.actionability != "mocked_module"
        {
            return Err(format!(
                "a mock reached through the undeclared bare alias `{specifier}` must keep the mocked_module limit, got {finding:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_declared_package_on_the_owner_path_still_drops_an_off_path_mock() -> Result<(), String> {
    // `lodash` is declared in package.json, so the walk reads it as a
    // package and the off-path mock of `./store` is still dropped.
    const KINDS_LODASH: &str = "import { trimmed } from \"./labels\";\nimport { camelCase } from \"lodash\";\nimport { join } from \"path\";\nexport function normalize(kind: string): string {\n  return join(camelCase(trimmed(kind)).toLowerCase());\n}\n";
    const PACKAGE_JSON: &str = "{ \"name\": \"repro\", \"private\": true, \"dependencies\": { \"lodash\": \"^4.17.21\" }, \"devDependencies\": { \"vitest\": \"^3.0.0\" } }\n";
    let overrides = [
        ("src/kinds.ts", KINDS_LODASH),
        ("tsconfig.json", TSCONFIG_AT_ONLY),
        ("package.json", PACKAGE_JSON),
    ];
    let unmocked = owner_finding_with("lodash-unmocked", None, &overrides)?;
    let mocked = owner_finding_with("lodash", Some("./store"), &overrides)?;
    if mocked.static_limit.is_some()
        || mocked.class != unmocked.class
        || mocked.actionability != unmocked.actionability
    {
        return Err(format!(
            "a declared package on the owner path must not keep an off-path mock: {unmocked:?} vs {mocked:?}"
        ));
    }
    Ok(())
}
