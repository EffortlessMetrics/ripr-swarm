//! #15342: a test that imports its package root (`..`), whose `main` is
//! git-ignored build output, still gets a name-only heuristic link to the
//! owner. The Missing check then advised "add a direct Jest/Vitest owner
//! call", although the test already calls the owner, and the build-output
//! disclosure was skipped because the heuristic link counted as credit. The
//! finding must name the build-output import instead.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = "export default function mitt(all?: Map<string, Array<() => void>>) {\n  all = all || new Map();\n  return {\n    all,\n    off(type: string, handler?: () => void) {\n      const handlers = all!.get(type);\n      if (handlers) {\n        if (!handler) {\n          handlers.splice(0, 1);\n        }\n      }\n    },\n  };\n}\n";
const DIFF: &str = "diff --git a/src/index.ts b/src/index.ts
--- a/src/index.ts
+++ b/src/index.ts
@@ -8 +8 @@
-        if (handler) {
+        if (!handler) {
";

struct Subject(PathBuf);

impl Subject {
    fn create(import: &str) -> Result<Self, String> {
        Self::create_beside(import, None)
    }

    /// An empty `import` leaves the owner import out of the subject test.
    /// `sibling` is the text of `test/a_test.ts`, read before the subject test.
    fn create_beside(import: &str, sibling: Option<&str>) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-build-output-import-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("test")).map_err(|e| e.to_string())?;
        let import = if import.is_empty() {
            String::new()
        } else {
            format!("import mitt from '{import}';\n")
        };
        let test = format!(
            "{import}import {{ expect }} from 'chai';\n\ndescribe('mitt', () => {{\n  it('accepts a map', () => {{\n    const map = new Map();\n    const inst = mitt(map);\n    expect(inst.all).to.equal(map);\n  }});\n}});\n"
        );
        let manifest = r#"{"name":"mitt","main":"dist/mitt.js","source":"src/index.ts","scripts":{"test":"mocha"},"devDependencies":{"mocha":"^10.0.0","chai":"^4.0.0"}}"#;
        for (name, body) in [
            ("package.json", manifest),
            ("package-lock.json", "{}"),
            (".gitignore", "dist/\n"),
            ("src/index.ts", SOURCE),
            ("test/index_test.ts", test.as_str()),
            ("change.diff", DIFF),
        ]
        .into_iter()
        .chain(sibling.map(|body| ("test/a_test.ts", body)))
        {
            std::fs::write(root.join(name), body).map_err(|e| e.to_string())?;
        }
        // The heuristic link reads tracked files, so commit the subject. The
        // ceiling keeps git from finding a checkout around the temp dir.
        let ceiling = root.parent().map(PathBuf::from).unwrap_or_default();
        for args in [
            &["init", "-q"][..],
            &["add", "-A"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-qm",
                "init",
            ][..],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .env("GIT_CEILING_DIRECTORIES", &ceiling)
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("git {args:?} failed: {status}"));
            }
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
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
    }

    fn missing(&self) -> Result<Vec<String>, String> {
        let doc = self.finding()?;
        Ok(doc["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|finding| finding["missing"].as_array().cloned().unwrap_or_default())
            .filter_map(|line| line.as_str().map(str::to_string))
            .collect())
    }
}

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_package_root_import_built_to_dist_names_the_build_output() -> Result<(), String> {
    let subject = Subject::create("..")?;
    let missing = subject.missing()?;
    let line = missing
        .iter()
        .find(|line| line.starts_with("Only heuristic TypeScript test links"))
        .ok_or_else(|| format!("expected the heuristic-link reading: {missing:?}"))?;
    for fragment in [
        "imports `..`",
        "`dist/mitt.js` is build output",
        "`src/index.ts`",
    ] {
        if !line.contains(fragment) {
            return Err(format!("missing `{fragment}` in: {line}"));
        }
    }
    if line.contains("add a direct Jest/Vitest owner call") {
        return Err(format!("the test already calls the owner: {line}"));
    }
    let doc = subject.finding()?;
    let next = doc
        .get("findings")
        .and_then(|v| v.as_array())
        .and_then(|rows| rows.first())
        .and_then(|row| row.get("recommended_next_step"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if next.contains("add a direct owner call") {
        return Err(format!("next step should name the source import: {next}"));
    }
    if !next.contains("imports the tracked source file directly") {
        return Err(format!("expected source-import next step: {next}"));
    }
    Ok(())
}

#[test]
fn a_source_import_keeps_its_own_reading() -> Result<(), String> {
    // Control: importing the source entry resolves, so no build-output text.
    let missing = Subject::create("../src")?.missing()?;
    if missing.iter().any(|line| line.contains("build output")) {
        return Err(format!("a source import is not build output: {missing:?}"));
    }
    Ok(())
}

/// A test file whose import of the owner resolves to no workspace file.
const STALE_SIBLING: &str = "import mitt from '../lib/gone';\nimport { expect } from 'chai';\n\ndescribe('gone', () => {\n  it('is stale', () => {\n    expect(mitt).to.equal(mitt);\n  });\n});\n";

#[test]
fn a_stale_import_in_another_test_does_not_replace_the_build_output() -> Result<(), String> {
    let line = |import: &str| -> Result<String, String> {
        let missing = Subject::create_beside(import, Some(STALE_SIBLING))?.missing()?;
        missing
            .iter()
            .find(|line| line.starts_with("Only heuristic TypeScript test links"))
            .cloned()
            .ok_or_else(|| format!("expected the heuristic-link reading: {missing:?}"))
    };
    let build_output = line("..")?;
    if !build_output.contains("`dist/mitt.js` is build output")
        || build_output.contains("resolves to no workspace file")
    {
        return Err(format!("expected the build-output import: {build_output}"));
    }
    // Without a build-output import the stale sibling is not the cause either.
    let stale = line("")?;
    if stale.contains("build output") || stale.contains("resolves to no workspace file") {
        return Err(format!("expected the generic reading: {stale}"));
    }
    Ok(())
}
