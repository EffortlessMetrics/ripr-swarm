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

fn expect_no_static_path(json: &str, label: &str) -> Result<(), String> {
    if !json.contains("\"language\": \"typescript\"") {
        return Err(format!("{label}: typescript adapter must have run: {json}"));
    }
    if !json.contains("\"classification\": \"no_static_path\"")
        || !json.contains("\"related_tests_total\": 0")
    {
        return Err(format!(
            "{label}: must read no_static_path with no related test: {json}"
        ));
    }
    if json.contains("typescript_path_alias_unresolved") {
        return Err(format!(
            "{label}: must not emit alias-gap disclosure without owner-name match: {json}"
        ));
    }
    Ok(())
}

/// Name-matched `#` or alias import that did not resolve (#16971).
fn expect_alias_gap_unknown(json: &str, label: &str) -> Result<(), String> {
    if !json.contains("\"language\": \"typescript\"") {
        return Err(format!("{label}: typescript adapter must have run: {json}"));
    }
    if !json.contains("\"classification\": \"static_unknown\"")
        || !json.contains("\"related_tests_total\": 0")
        || !json.contains("typescript_path_alias_unresolved")
    {
        return Err(format!(
            "{label}: name-matched unresolved `#` import must read static_unknown with typescript_path_alias_unresolved: {json}"
        ));
    }
    Ok(())
}

const DECOY: &str = "export function discountRate(tier: string): number {\n  return 0;\n}\n";

/// A root-package [`Subject`] with `extra` files written over it.
fn root_case(imports: &str, specifier: &str, extra: &[(&str, &str)]) -> Result<Subject, String> {
    let subject = Subject::create(".", &manifest(imports), specifier)?;
    for (name, body) in extra {
        subject.write(name, body)?;
    }
    Ok(subject)
}

#[test]
fn subpath_import_forms_relate_the_importing_test() -> Result<(), String> {
    let decoy = [("src/decoy/pricing.ts", DECOY), ("src/decoy.ts", DECOY)];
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
            "longest pattern prefix wins over a decoy",
            r##"{"#lib/*":"./src/decoy/*.ts","#lib/pri*":"./src/pri*.ts"}"##,
            "#lib/pricing",
        ),
        (
            "equal prefixes: the longer key wins over a decoy",
            r##"{"#a/*":"./src/decoy/*.ts","#a/*ing":"./src/*ing.ts"}"##,
            "#a/pricing",
        ),
        (
            "equal prefixes: the longer key wins even when it sorts first",
            r##"{"#a/*ng":"./src/decoy/*ng.ts","#a/*ing":"./src/*ing.ts"}"##,
            "#a/pricing",
        ),
        (
            "exact key wins over a pattern naming a decoy",
            r##"{"#*":"./src/decoy/*.ts","#pricing":"./src/pricing.ts"}"##,
            "#pricing",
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
        let subject = root_case(imports, specifier, &decoy)?;
        expect_related(&subject.json()?, label)?;
    }
    // A barrel that re-exports the owner from a `#` specifier.
    let subject = root_case(
        r##"{"#pricing":"./src/pricing.ts"}"##,
        "../src/index",
        &[(
            "src/index.ts",
            "export { discountRate } from \"#pricing\";\n",
        )],
    )?;
    expect_related(&subject.json()?, "barrel re-exporting from #pricing")
}

#[test]
fn unpinnable_subpath_imports_stay_unresolved() -> Result<(), String> {
    let decoy = [("src/decoy.ts", DECOY)];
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
            "a null condition may be the one that applies",
            r##"{"#pricing":{"node":null,"default":"./src/pricing.ts"}}"##,
            "#pricing",
        ),
        (
            "conditions naming two indexed sources",
            r##"{"#pricing":{"import":"./src/pricing.ts","require":"./src/decoy.ts"}}"##,
            "#pricing",
        ),
        (
            "a pattern needs a non-empty capture",
            r##"{"#pricing*":"./src/pricing.ts"}"##,
            "#pricing",
        ),
    ] {
        let subject = root_case(imports, specifier, &decoy)?;
        expect_alias_gap_unknown(&subject.json()?, label)?;
    }
    Ok(())
}

#[test]
fn a_target_escaping_the_importers_package_stays_unresolved() -> Result<(), String> {
    // The owner lives in `packages/b`, whose own test imports nothing that
    // resolves; `packages/a`'s test reaches it only through `./../b/...`.
    let subject = Subject::create(
        "packages/b",
        "{\"name\":\"b\",\"type\":\"module\",\"devDependencies\":{\"vitest\":\"^2.0.0\"}}",
        "#none",
    )?;
    subject.write(
        "package.json",
        "{\"private\":true,\"workspaces\":[\"packages/*\"]}",
    )?;
    subject.write(
        "packages/a/package.json",
        &manifest(r##"{"#pricing":"./../b/src/pricing.ts"}"##),
    )?;
    subject.write(
        "packages/a/test/pricing.test.ts",
        "import { it, expect } from \"vitest\";\nimport { discountRate } from \"#pricing\";\n\nit(\"pro discount\", () => {\n  expect(discountRate(\"pro\")).toBe(0.1);\n});\n",
    )?;
    expect_alias_gap_unknown(&subject.json()?, "target escaping the importer's package")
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

    // The nested package's own barrel re-exports through its own map.
    let subject = Subject::create(
        "packages/pricing",
        &manifest(r##"{"#pricing":"./src/pricing.ts"}"##),
        "../src/index",
    )?;
    subject.write(
        "packages/pricing/src/index.ts",
        "export { discountRate } from \"#pricing\";\n",
    )?;
    subject.write(
        "package.json",
        "{\"private\":true,\"workspaces\":[\"packages/*\"]}",
    )?;
    expect_related(&subject.json()?, "nested barrel, own imports")?;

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
    // A root source makes the workspace index read the outer manifest.
    subject.write("root.ts", "export const root = 1;\n")?;
    expect_alias_gap_unknown(&subject.json()?, "outer manifest's imports")?;

    // Same, through the nested package's own barrel.
    let subject = Subject::create(
        "packages/pricing",
        "{\"name\":\"pricing\",\"type\":\"module\",\"devDependencies\":{\"vitest\":\"^2.0.0\"}}",
        "../src/index",
    )?;
    subject.write(
        "packages/pricing/src/index.ts",
        "export { discountRate } from \"#pricing\";\n",
    )?;
    subject.write(
        "package.json",
        "{\"private\":true,\"workspaces\":[\"packages/*\"],\"imports\":{\"#pricing\":\"./packages/pricing/src/pricing.ts\"}}",
    )?;
    subject.write("root.ts", "export const root = 1;\n")?;
    // Test reaches through a relative barrel import, not a name-matched `#` specifier.
    expect_no_static_path(&subject.json()?, "nested barrel, outer manifest's imports")?;

    // A nearer manifest that is not valid JSON hides the outer map too.
    let subject = Subject::create("packages/pricing", "{ not json", "#pricing")?;
    subject.write(
        "package.json",
        "{\"private\":true,\"workspaces\":[\"packages/*\"],\"imports\":{\"#pricing\":\"./packages/pricing/src/pricing.ts\"}}",
    )?;
    subject.write("root.ts", "export const root = 1;\n")?;
    expect_alias_gap_unknown(&subject.json()?, "invalid nearer manifest")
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
    expect_alias_gap_unknown(&subject.json()?, "paths key names the decoy")
}

#[test]
fn workspace_exports_rank_equal_prefix_patterns_like_node() -> Result<(), String> {
    // `exports` shares the key order: the longer of two equal-prefix keys
    // wins, whichever sorts first, and a decoy under the other is not credited.
    for (label, exports) in [
        (
            "longer key sorts last",
            r#"{"./*":"./src/decoy/*.ts","./*ing":"./src/*ing.ts"}"#,
        ),
        (
            "longer key sorts first",
            r#"{"./*ng":"./src/decoy/*ng.ts","./*ing":"./src/*ing.ts"}"#,
        ),
    ] {
        let subject = Subject::create(
            "packages/pricing",
            &format!(
                "{{\"name\":\"@acme/pricing\",\"type\":\"module\",\"exports\":{exports},\"devDependencies\":{{\"vitest\":\"^2.0.0\"}}}}"
            ),
            "@acme/pricing/pricing",
        )?;
        subject.write(
            "package.json",
            "{\"private\":true,\"workspaces\":[\"packages/*\"]}",
        )?;
        subject.write("packages/pricing/src/decoy/pricing.ts", DECOY)?;
        expect_related(&subject.json()?, label)?;
    }
    Ok(())
}

#[test]
fn every_target_wildcard_takes_the_capture() -> Result<(), String> {
    // Node substitutes the capture into every `*` of the target:
    // `#feature/pricing` -> `./src/pricing/index-pricing.ts`.
    let subject = root_case(
        r##"{"#feature/*":"./src/*/index-*.ts"}"##,
        "#feature/pricing",
        &[
            ("src/pricing/index-pricing.ts", SOURCE),
            (
                "change.diff",
                "diff --git a/src/pricing/index-pricing.ts b/src/pricing/index-pricing.ts\n--- a/src/pricing/index-pricing.ts\n+++ b/src/pricing/index-pricing.ts\n@@ -1,3 +1,3 @@\n export function discountRate(tier: string): number {\n-  return tier === \"pro\" ? 0.1 : 0;\n+  return tier === \"pro\" ? 0.2 : 0;\n }\n",
            ),
        ],
    )?;
    expect_related(&subject.json()?, "repeated target wildcard")
}
