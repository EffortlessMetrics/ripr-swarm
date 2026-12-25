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
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-build-output-import-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("test")).map_err(|e| e.to_string())?;
        let test = format!(
            "import mitt from '{import}';\nimport {{ expect }} from 'chai';\n\ndescribe('mitt', () => {{\n  it('accepts a map', () => {{\n    const map = new Map();\n    const inst = mitt(map);\n    expect(inst.all).to.equal(map);\n  }});\n}});\n"
        );
        let manifest = r#"{"name":"mitt","main":"dist/mitt.js","source":"src/index.ts","scripts":{"test":"mocha"},"devDependencies":{"mocha":"^10.0.0","chai":"^4.0.0"}}"#;
        for (name, body) in [
            ("package.json", manifest),
            ("package-lock.json", "{}"),
            (".gitignore", "dist/\n"),
            ("src/index.ts", SOURCE),
            ("test/index_test.ts", test.as_str()),
            ("change.diff", DIFF),
        ] {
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

    fn missing(&self) -> Result<Vec<String>, String> {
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
        let doc: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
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
    let missing = Subject::create("..")?.missing()?;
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
