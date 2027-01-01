//! RIPR-SPEC-0099 (#12754): a `paths` alias resolves under the importing
//! test's own package config, never the workspace-root map, and stays
//! unresolved when the package config cannot be modeled exactly.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const BODY: &str = "export function discountRate(tier: string): number {\n  return tier === \"pro\" ? 0.2 : 0;\n}\n";
const TEST: &str = "import { it, expect } from \"vitest\";\nimport { discountRate } from \"@/pricing\";\n\nit(\"pro discount\", () => {\n  expect(discountRate(\"pro\")).toBe(0.1);\n});\n";

fn diff_for(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,3 +1,3 @@\n export function discountRate(tier: string): number {{\n-  return tier === \"pro\" ? 0.1 : 0;\n+  return tier === \"pro\" ? 0.2 : 0;\n }}\n"
    )
}

struct Subject(PathBuf);

impl Subject {
    fn create(root_config: Option<&str>, package_config: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-monorepo-alias-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut files = vec![
            (
                "ripr.toml",
                "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
            ),
            (
                "package.json",
                "{\"name\":\"monorepo\",\"devDependencies\":{\"vitest\":\"^2.0.0\"}}",
            ),
            ("packages/a/tsconfig.json", package_config),
            ("packages/a/src/pricing.ts", BODY),
            ("packages/a/test/pricing.test.ts", TEST),
            // Same-named decoy that only the root map would reach.
            ("shared/pricing.ts", BODY),
        ];
        if let Some(config) = root_config {
            files.push(("tsconfig.json", config));
        }
        for (name, body) in files {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, body).map_err(|e| e.to_string())?;
        }
        Ok(Self(root))
    }

    fn write(&self, name: &str, body: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), body).map_err(|e| e.to_string())
    }

    fn json(&self, changed: &str) -> Result<String, String> {
        self.json_from(changed, &self.0, self.0.as_os_str())
    }

    /// `ripr check` from `cwd` with the workspace root spelled `root`.
    fn json_from(
        &self,
        changed: &str,
        cwd: &std::path::Path,
        root: &std::ffi::OsStr,
    ) -> Result<String, String> {
        std::fs::write(self.0.join("change.diff"), diff_for(changed)).map_err(|e| e.to_string())?;
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(cwd)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(root)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|e| e.to_string())?;
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ROOT: &str = "{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"shared/*\"]}}}";
const PACKAGE: &str = "{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"src/*\"]}}}";

#[test]
fn package_config_credits_the_package_owner_over_the_root_decoy() -> Result<(), String> {
    let subject = Subject::create(Some(ROOT), PACKAGE)?;
    let json = subject.json("packages/a/src/pricing.ts")?;
    if !json.contains("\"classification\": \"exposed\"")
        || !json.contains("packages/a/test/pricing.test.ts")
    {
        return Err(format!("package test must reach its own owner: {json}"));
    }
    // The root decoy is not reached by package a's test.
    let decoy = subject.json("shared/pricing.ts")?;
    if decoy.contains("\"classification\": \"exposed\"") {
        return Err(format!("root decoy must not be credited: {decoy}"));
    }
    Ok(())
}

#[test]
fn package_only_config_resolves_without_a_root_tsconfig() -> Result<(), String> {
    let subject = Subject::create(None, PACKAGE)?;
    let json = subject.json("packages/a/src/pricing.ts")?;
    if !json.contains("\"classification\": \"exposed\"")
        || !json.contains("packages/a/test/pricing.test.ts")
    {
        return Err(format!("package-only config must resolve: {json}"));
    }
    Ok(())
}

#[test]
fn unmodelable_package_config_stays_unresolved() -> Result<(), String> {
    // The `references` entry names a project config that does not exist, so
    // the package config cannot be modeled exactly even though it declares
    // its own baseUrl and paths.
    let subject = Subject::create(
        Some(ROOT),
        "{\"references\":[{\"path\":\"../b\"}],\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"src/*\"]}}}",
    )?;
    let json = subject.json("packages/a/src/pricing.ts")?;
    if json.contains("\"classification\": \"exposed\"") {
        return Err(format!(
            "an unmodelable package config must not credit: {json}"
        ));
    }
    if !json.contains("typescript_path_alias_unresolved") {
        return Err(format!("the miss must stay disclosed: {json}"));
    }
    if !json.contains("nearest package tsconfig.json/jsconfig.json") {
        return Err(format!("the cause must name the package config: {json}"));
    }
    Ok(())
}

#[test]
fn cross_directory_extends_resolves_at_the_declaring_base() -> Result<(), String> {
    // #11204: the package config inherits `baseUrl` and `paths` from a base
    // in another directory; `baseUrl` stays anchored at the base, as `tsc`
    // resolves it, so `@/pricing` names the package's own owner.
    let subject = Subject::create(Some(ROOT), "{\"extends\":\"../tsconfig.base.json\"}")?;
    subject.write(
        "packages/tsconfig.base.json",
        "{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"a/src/*\"]}}}",
    )?;
    let json = subject.json("packages/a/src/pricing.ts")?;
    if !json.contains("\"classification\": \"exposed\"")
        || !json.contains("packages/a/test/pricing.test.ts")
    {
        return Err(format!("the inherited base anchor must resolve: {json}"));
    }
    let decoy = subject.json("shared/pricing.ts")?;
    if decoy.contains("\"classification\": \"exposed\"") {
        return Err(format!("root decoy must not be credited: {decoy}"));
    }
    Ok(())
}

#[test]
fn an_extends_chain_resolves_under_every_root_spelling() -> Result<(), String> {
    // #20820: `.` is the default from the repository root. A base followed
    // out of the package directory lost it, so the alias stayed unresolved
    // there while an absolute root credited the same test.
    let subject = Subject::create(None, "{\"extends\":\"../../tsconfig.base.json\"}")?;
    subject.write(
        "tsconfig.base.json",
        "{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"packages/a/src/*\"]}}}",
    )?;
    let package = subject.0.join("packages/a");
    for (cwd, root) in [
        (&subject.0, "."),
        (&package, "../.."),
        (&package, "./../.."),
    ] {
        let json = subject.json_from("packages/a/src/pricing.ts", cwd, root.as_ref())?;
        if !json.contains("\"classification\": \"exposed\"")
            || !json.contains("packages/a/test/pricing.test.ts")
        {
            return Err(format!("root `{root}` must follow the chain: {json}"));
        }
    }
    Ok(())
}

#[test]
fn a_referenced_sibling_project_resolves_under_a_relative_root() -> Result<(), String> {
    let subject = Subject::create(
        None,
        "{\"files\":[],\"references\":[{\"path\":\"./tsconfig.app.json\"}]}",
    )?;
    subject.write("packages/a/tsconfig.app.json", PACKAGE)?;
    let json = subject.json_from("packages/a/src/pricing.ts", &subject.0, ".".as_ref())?;
    if !json.contains("\"classification\": \"exposed\"") {
        return Err(format!("the referenced project must resolve: {json}"));
    }
    Ok(())
}

#[test]
fn an_extends_base_outside_a_relative_root_stays_unresolved() -> Result<(), String> {
    // The base is a real file one level above the analyzed root, so only the
    // root bound can refuse it.
    let subject = Subject::create(None, PACKAGE)?;
    subject.write(
        "tsconfig.base.json",
        "{\"compilerOptions\":{\"baseUrl\":\"./packages/a\",\"paths\":{\"@/*\":[\"src/*\"]}}}",
    )?;
    subject.write(
        "packages/a/tsconfig.json",
        "{\"extends\":\"../../tsconfig.base.json\"}",
    )?;
    let package = subject.0.join("packages/a");
    std::fs::write(
        package.join("package.json"),
        "{\"name\":\"a\",\"devDependencies\":{\"vitest\":\"^2.0.0\"}}",
    )
    .map_err(|e| e.to_string())?;
    std::fs::copy(subject.0.join("ripr.toml"), package.join("ripr.toml"))
        .map_err(|e| e.to_string())?;
    let absolute = package.clone().into_os_string();
    for root in [std::ffi::OsStr::new("."), absolute.as_os_str()] {
        let json = subject.json_from("src/pricing.ts", &package, root)?;
        if json.contains("\"classification\": \"exposed\"") {
            return Err(format!("a base above the root must not be read: {json}"));
        }
        if !json.contains("typescript_path_alias_unresolved") {
            return Err(format!("the miss must stay disclosed: {json}"));
        }
    }
    Ok(())
}
