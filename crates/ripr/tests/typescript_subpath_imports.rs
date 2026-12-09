//! RIPR-SPEC-0099 amendment: a `#` subpath import (`package.json` `imports`)
//! relates the test that imports the changed owner through it, under the
//! importer's NEAREST manifest, and fails closed on any target this cannot
//! pin to one workspace source. A `tsconfig` `paths` key keeps precedence.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const RIPR_TOML: &str = "[languages]\nenabled = [\"typescript\"]\n";
const SOURCE: &str = "export function discountRate(tier: string): number {\n  return tier === \"pro\" ? 0.2 : 0;\n}\n";

/// A workspace whose package lives in `pkg` (`.` for the root): the changed
/// owner in `<pkg>/src/pricing.ts` and a Vitest test in `<pkg>/test/` that
/// imports it as `specifier`.
struct Subject(PathBuf);

impl Subject {
    fn create(pkg: &str, manifest: &str, specifier: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-subpath-imports-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let subject = Self(root);
        let prefix = if pkg == "." {
            String::new()
        } else {
            format!("{pkg}/")
        };
        subject.write("ripr.toml", RIPR_TOML)?;
        subject.write(&format!("{prefix}package.json"), manifest)?;
        subject.write(&format!("{prefix}src/pricing.ts"), SOURCE)?;
        subject.write(
            &format!("{prefix}test/pricing.test.ts"),
            &format!(
                "import {{ it, expect }} from \"vitest\";\nimport {{ discountRate }} from \"{specifier}\";\n\nit(\"pro discount\", () => {{\n  expect(discountRate(\"pro\")).toBe(0.1);\n}});\n"
            ),
        )?;
        subject.write(
            "change.diff",
            &format!(
                "diff --git a/{prefix}src/pricing.ts b/{prefix}src/pricing.ts\n--- a/{prefix}src/pricing.ts\n+++ b/{prefix}src/pricing.ts\n@@ -1,3 +1,3 @@\n export function discountRate(tier: string): number {{\n-  return tier === \"pro\" ? 0.1 : 0;\n+  return tier === \"pro\" ? 0.2 : 0;\n }}\n"
            ),
        )?;
        Ok(subject)
    }

    fn write(&self, name: &str, body: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, body).map_err(|e| e.to_string())
    }

    fn json(&self) -> Result<String, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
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

fn manifest(imports: &str) -> String {
    format!(
        "{{\"name\":\"subpath\",\"type\":\"module\",\"imports\":{imports},\"devDependencies\":{{\"vitest\":\"^2.0.0\"}}}}"
    )
}

fn expect_related(json: &str, label: &str) -> Result<(), String> {
    if !json.contains("\"language\": \"typescript\"") {
        return Err(format!("{label}: typescript adapter must have run: {json}"));
    }
    if !json.contains("\"classification\": \"exposed\"") || !json.contains("test/pricing.test.ts") {
        return Err(format!(
            "{label}: the `#` import must relate the test: {json}"
        ));
    }
    Ok(())
}

fn expect_unrelated(json: &str, label: &str) -> Result<(), String> {
    if !json.contains("\"language\": \"typescript\"") {
        return Err(format!("{label}: typescript adapter must have run: {json}"));
    }
    if !json.contains("\"classification\": \"no_static_path\"")
        || !json.contains("\"related_tests_total\": 0")
    {
        return Err(format!(
            "{label}: the `#` import must stay unresolved: {json}"
        ));
    }
    Ok(())
}

#[test]
fn subpath_import_forms_relate_the_importing_test() -> Result<(), String> {
    for (label, imports, specifier) in [
        (
            "exact key",
            r##"{"#pricing":"./src/pricing.ts"}"##,
            "#pricing",
        ),
        (
            "pattern key",
            r##"{"#lib/*":"./src/*.ts"}"##,
            "#lib/pricing",
        ),
        (
            "longest pattern prefix wins",
            r##"{"#lib/*":"./dist/*.js","#lib/pri*":"./src/pri*.ts"}"##,
            "#lib/pricing",
        ),
        (
            "js target names its ts source",
            r##"{"#lib/*":"./src/*.js"}"##,
            "#lib/pricing",
        ),
        (
            "conditions with an unindexed build target",
            r##"{"#pricing":{"types":"./src/pricing.ts","default":"./dist/pricing.js"}}"##,
            "#pricing",
        ),
        (
            "build output mirrored to src",
            r##"{"#pricing":"./dist/pricing.js"}"##,
            "#pricing",
        ),
    ] {
        let subject = Subject::create(".", &manifest(imports), specifier)?;
        expect_related(&subject.json()?, label)?;
    }
    Ok(())
}

#[test]
fn unpinnable_subpath_imports_stay_unresolved() -> Result<(), String> {
    for (label, imports, specifier) in [
        (
            "no matching key",
            r##"{"#other":"./src/pricing.ts"}"##,
            "#pricing",
        ),
        (
            "a condition names another package",
            r##"{"#pricing":{"node":"./src/pricing.ts","default":"pricing-polyfill"}}"##,
            "#pricing",
        ),
        (
            "a null target excludes the key",
            r##"{"#pricing":null}"##,
            "#pricing",
        ),
        (
            "a target escaping the package",
            r##"{"#pricing":"./../outside/pricing.ts"}"##,
            "#pricing",
        ),
    ] {
        let subject = Subject::create(".", &manifest(imports), specifier)?;
        expect_unrelated(&subject.json()?, label)?;
    }
    Ok(())
}

#[test]
fn the_nearest_manifest_owns_the_imports_map() -> Result<(), String> {
    // The importer's own package declares the key: related.
    let subject = Subject::create(
        "packages/pricing",
        &manifest(r##"{"#pricing":"./src/pricing.ts"}"##),
        "#pricing",
    )?;
    subject.write(
        "package.json",
        "{\"private\":true,\"workspaces\":[\"packages/*\"]}",
    )?;
    expect_related(&subject.json()?, "nested package's own imports")?;

    // Only the workspace root declares it; Node stops at the nearer manifest.
    let subject = Subject::create(
        "packages/pricing",
        "{\"name\":\"pricing\",\"type\":\"module\",\"devDependencies\":{\"vitest\":\"^2.0.0\"}}",
        "#pricing",
    )?;
    subject.write(
        "package.json",
        "{\"private\":true,\"workspaces\":[\"packages/*\"],\"imports\":{\"#pricing\":\"./packages/pricing/src/pricing.ts\"}}",
    )?;
    expect_unrelated(&subject.json()?, "outer manifest's imports")
}

#[test]
fn a_tsconfig_paths_key_takes_precedence_over_imports() -> Result<(), String> {
    let subject = Subject::create(
        ".",
        &manifest(r##"{"#pricing":"./src/pricing.ts"}"##),
        "#pricing",
    )?;
    subject.write(
        "src/decoy.ts",
        "export function discountRate(tier: string): number {\n  return 0;\n}\n",
    )?;
    subject.write(
        "tsconfig.json",
        "{\"compilerOptions\":{\"paths\":{\"#pricing\":[\"./src/decoy.ts\"]}}}",
    )?;
    expect_unrelated(&subject.json()?, "paths key names the decoy")
}
