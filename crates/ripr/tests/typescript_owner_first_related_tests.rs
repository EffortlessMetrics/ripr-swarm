//! #15626 item 3: among equally related, equally strong tests, the changed
//! owner's own module directory comes first. date-fns keeps each function in
//! `src/<name>/index.ts` with `src/<name>/test.ts`; a sibling module's test
//! that also calls the owner (`src/getDefaultOptions/test.ts`) sorted first
//! alphabetically, so the first related test and the `verify:` command named
//! the wrong module.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "export function startOfWeek(day: number, weekStartsOn = 0): number {\n  return day - weekStartsOn;\n}\n";
const OWN_TEST: &str = "import { expect, it } from 'vitest';\nimport { startOfWeek } from './index';\nit('starts the week on the default day', () => {\n  expect(startOfWeek(3)).toBe(3);\n});\n";
const SIBLING_TEST: &str = "import { expect, it } from 'vitest';\nimport { startOfWeek } from '../startOfWeek/index';\nit('reads default options through startOfWeek', () => {\n  expect(startOfWeek(5)).toBe(5);\n});\n";
const DIFF: &str = "diff --git a/src/startOfWeek/index.ts b/src/startOfWeek/index.ts
--- a/src/startOfWeek/index.ts
+++ b/src/startOfWeek/index.ts
@@ -1,3 +1,3 @@
-export function startOfWeek(day: number, weekStartsOn = 0): number {
+export function startOfWeek(day: number, weekStartsOn = 1): number {
   return day - weekStartsOn;
 }
";

struct Subject(PathBuf);

impl Subject {
    fn create(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-owner-first-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (name, body) in files {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, body).map_err(|e| e.to_string())?;
        }
        Ok(Self(root))
    }

    fn finding(&self) -> Result<serde_json::Value, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ripr check failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let json: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        json["findings"]
            .as_array()
            .and_then(|findings| findings.first())
            .cloned()
            .ok_or_else(|| format!("no finding: {json}"))
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn related_files(finding: &serde_json::Value) -> Vec<String> {
    finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|test| test["file"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn verify_command(finding: &serde_json::Value) -> Option<String> {
    finding["evidence"].as_array()?.iter().find_map(|line| {
        line.as_str()?
            .strip_prefix("typescript_verify_command: ")
            .map(str::to_string)
    })
}

/// The package root the finding names as the command's working directory.
fn package_root(finding: &serde_json::Value) -> Option<String> {
    finding["evidence"].as_array()?.iter().find_map(|line| {
        line.as_str()?
            .strip_prefix("typescript_package_root: ")
            .map(str::to_string)
    })
}

const MANIFEST: &str = r#"{"name":"s","type":"module","devDependencies":{"vitest":"^3.0.0"}}"#;

/// A workspace root that is itself a package: the changed file's package can
/// be the workspace root, and it encloses every nested manifest below it.
const WORKSPACE_MANIFEST: &str = r#"{"name":"ws","private":true,"workspaces":["packages/*"],"devDependencies":{"vitest":"^3.0.0"}}"#;

#[test]
fn owner_directory_tests_rank_first_and_name_the_verify_target() -> Result<(), String> {
    let subject = Subject::create(&[
        ("package.json", MANIFEST),
        ("package-lock.json", "{}"),
        ("src/startOfWeek/index.ts", OWNER),
        ("src/startOfWeek/test.ts", OWN_TEST),
        ("src/getDefaultOptions/test.ts", SIBLING_TEST),
        ("change.diff", DIFF),
    ])?;
    let finding = subject.finding()?;
    let files = related_files(&finding);
    if files != ["src/startOfWeek/test.ts", "src/getDefaultOptions/test.ts"] {
        return Err(format!(
            "expected owner-first order, got {files:?}: {finding}"
        ));
    }
    if verify_command(&finding).as_deref()
        != Some("npx --no-install vitest run src/startOfWeek/test.ts")
    {
        return Err(format!("verify must target the owner's test: {finding}"));
    }
    Ok(())
}

/// Control: with no test in the owner's directory, the sibling test is still
/// related and still the verify target.
#[test]
fn a_sibling_test_alone_stays_related_and_verified() -> Result<(), String> {
    let subject = Subject::create(&[
        ("package.json", MANIFEST),
        ("package-lock.json", "{}"),
        ("src/startOfWeek/index.ts", OWNER),
        ("src/getDefaultOptions/test.ts", SIBLING_TEST),
        ("change.diff", DIFF),
    ])?;
    let finding = subject.finding()?;
    if related_files(&finding) != ["src/getDefaultOptions/test.ts"] {
        return Err(format!("sibling test must stay related: {finding}"));
    }
    if verify_command(&finding).as_deref()
        != Some("npx --no-install vitest run src/getDefaultOptions/test.ts")
    {
        return Err(format!(
            "sibling test must stay the verify target: {finding}"
        ));
    }
    Ok(())
}

/// #17529: in a workspace the related test often lives in another package
/// than the changed file. The verify command runs that test, so its package
/// root, framework and runner come from the test's package: here only
/// `packages/b` declares vitest, and the command is relative to `packages/b`,
/// the `typescript_package_root` its working directory is taken from.
#[test]
fn a_test_in_another_workspace_package_is_verified_from_its_own_package() -> Result<(), String> {
    let owner_diff = DIFF.replace("src/startOfWeek/index.ts", "packages/a/src/index.ts");
    let cross_test = OWN_TEST.replace("'./index'", "'../../a/src/index'");
    let subject = Subject::create(&[
        (
            "package.json",
            r#"{"name":"ws","private":true,"workspaces":["packages/*"]}"#,
        ),
        ("package-lock.json", "{}"),
        ("packages/a/package.json", r#"{"name":"a","type":"module"}"#),
        ("packages/a/src/index.ts", OWNER),
        ("packages/b/package.json", MANIFEST),
        ("packages/b/test/b.test.ts", &cross_test),
        ("change.diff", &owner_diff),
    ])?;
    let finding = subject.finding()?;
    if related_files(&finding) != ["packages/b/test/b.test.ts"] {
        return Err(format!("b's test must be related: {finding}"));
    }
    if verify_command(&finding).as_deref() != Some("npx --no-install vitest run test/b.test.ts") {
        return Err(format!(
            "verify must run b's test from b's package: {finding}"
        ));
    }
    let evidence = finding["evidence"].to_string();
    if !evidence.contains("typescript_package_root: packages/b")
        || evidence.contains("typescript_test_runner_unresolved")
    {
        return Err(format!(
            "package facts must be b's, with the runner resolved: {finding}"
        ));
    }
    Ok(())
}

/// #17529 rule row: a nested package that declares a framework keeps its own
/// route. The package can run the test itself, so the enclosing package's
/// route is not the one that runs it.
#[test]
fn a_nested_package_that_declares_a_framework_keeps_its_own_route() -> Result<(), String> {
    let owner_diff = DIFF.replace("src/startOfWeek/index.ts", "packages/a/src/index.ts");
    let nested_test = OWN_TEST.replace("'./index'", "'../../src/index'");
    let subject = Subject::create(&[
        ("package.json", WORKSPACE_MANIFEST),
        ("package-lock.json", "{}"),
        ("packages/a/package.json", MANIFEST),
        ("packages/a/src/index.ts", OWNER),
        ("packages/a/child/package.json", MANIFEST),
        ("packages/a/child/test/b.test.ts", &nested_test),
        ("change.diff", &owner_diff),
    ])?;
    let finding = subject.finding()?;
    if verify_command(&finding).as_deref() != Some("npx --no-install vitest run test/b.test.ts") {
        return Err(format!(
            "verify must run the nested package's own test from its own root: {finding}"
        ));
    }
    if package_root(&finding).as_deref() != Some("packages/a/child") {
        return Err(format!(
            "the package facts must be the nested package's: {finding}"
        ));
    }
    Ok(())
}

/// #17529 rule row: the workspace-root package encloses every nested
/// manifest. The changed file's package is the workspace root here, so a
/// nested package with only a bare manifest does not take the route away from
/// the package that collects its test.
#[test]
fn the_workspace_root_package_encloses_every_nested_manifest() -> Result<(), String> {
    let owner_diff = DIFF.replace("src/startOfWeek/index.ts", "src/index.ts");
    let nested_test = OWN_TEST.replace("'./index'", "'../../src/index'");
    let subject = Subject::create(&[
        ("package.json", WORKSPACE_MANIFEST),
        ("package-lock.json", "{}"),
        ("src/index.ts", OWNER),
        ("child/package.json", r#"{"name":"child","type":"module"}"#),
        ("child/test/b.test.ts", &nested_test),
        ("change.diff", &owner_diff),
    ])?;
    let finding = subject.finding()?;
    if verify_command(&finding).as_deref()
        != Some("npx --no-install vitest run child/test/b.test.ts")
    {
        return Err(format!(
            "the workspace-root package keeps the route for a nested manifest: {finding}"
        ));
    }
    if package_root(&finding).as_deref() != Some(".") {
        return Err(format!(
            "the package facts must be the workspace root's: {finding}"
        ));
    }
    Ok(())
}

/// #17529 rule row: a nested package that only configures a framework
/// borrows nothing. The enclosing package's config may not collect its test,
/// so the nested package keeps its own facts and names no command.
#[test]
fn a_nested_package_that_only_configures_a_framework_borrows_nothing() -> Result<(), String> {
    let owner_diff = DIFF.replace("src/startOfWeek/index.ts", "packages/a/src/index.ts");
    let nested_test = OWN_TEST.replace("'./index'", "'../../src/index'");
    let subject = Subject::create(&[
        ("package.json", WORKSPACE_MANIFEST),
        ("package-lock.json", "{}"),
        ("packages/a/package.json", MANIFEST),
        ("packages/a/src/index.ts", OWNER),
        (
            "packages/a/child/package.json",
            r#"{"name":"child","type":"module"}"#,
        ),
        ("packages/a/child/vitest.config.ts", "export default {};\n"),
        ("packages/a/child/test/b.test.ts", &nested_test),
        ("change.diff", &owner_diff),
    ])?;
    let finding = subject.finding()?;
    if verify_command(&finding).is_some() {
        return Err(format!(
            "a package that only configures a framework must not borrow the enclosing route: {finding}"
        ));
    }
    if package_root(&finding).as_deref() != Some("packages/a/child") {
        return Err(format!(
            "the package facts must be the nested package's own: {finding}"
        ));
    }
    Ok(())
}

/// #17529 rule row: a sibling package that names no tooling keeps its own
/// facts and names no command. The changed file's package is not the
/// sibling's working directory, so a path relative to it would not exist
/// there.
#[test]
fn a_sibling_package_without_tooling_names_no_command() -> Result<(), String> {
    let owner_diff = DIFF.replace("src/startOfWeek/index.ts", "packages/a/src/index.ts");
    let sibling_test = OWN_TEST.replace("'./index'", "'../../a/src/index'");
    let subject = Subject::create(&[
        ("package.json", WORKSPACE_MANIFEST),
        ("package-lock.json", "{}"),
        ("packages/a/package.json", MANIFEST),
        ("packages/a/src/index.ts", OWNER),
        ("packages/b/package.json", r#"{"name":"b","type":"module"}"#),
        ("packages/b/test/b.test.ts", &sibling_test),
        ("change.diff", &owner_diff),
    ])?;
    let finding = subject.finding()?;
    if verify_command(&finding).is_some() {
        return Err(format!(
            "a sibling package that cannot run the test must not borrow the owning package's route: {finding}"
        ));
    }
    if package_root(&finding).as_deref() != Some("packages/b") {
        return Err(format!(
            "the package facts must be the sibling package's own: {finding}"
        ));
    }
    Ok(())
}
