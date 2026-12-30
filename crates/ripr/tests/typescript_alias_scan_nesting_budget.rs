//! #17468: the directory-link alias scan in TypeScript workspace discovery
//! parses every indexed file to decide whether one imports through the link.
//! That parse ran on the walk thread's stack without the nesting budget, so a
//! deeply nested file in a workspace that also holds a directory symlink
//! aborted `ripr check` with a stack overflow. Real producer path through the
//! CLI on an isolated temp workspace.

#![cfg(all(unix, feature = "lang-typescript"))]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = "export function add(a: number, b: number) { return a - b; }\n";

const TEST: &str = "import { add } from \"./add\";
import { test, expect } from \"vitest\";
test(\"a\", () => { expect(add(1, 2)).toBe(3); });
";

const DIFF: &str = "diff --git a/src/add.ts b/src/add.ts
index 0000000..1111111 100644
--- a/src/add.ts
+++ b/src/add.ts
@@ -1 +1 @@
-export function add(a: number, b: number) { return a + b; }
+export function add(a: number, b: number) { return a - b; }
";

/// Far past the parse nesting budget and deep enough to overflow an
/// unguarded parse on the analysis thread's stack.
const DEPTH: usize = 200_000;

/// Runs `ripr check --format json` on a workspace with `src/alias -> ../lib`
/// and a `lib/deep.ts` holding `DEPTH` nested parentheses.
fn check_with_alias(with_link: bool) -> Result<serde_json::Value, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-ts-alias-scan-nesting-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |path: &str, text: &str| -> Result<(), String> {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {path}: {error}"))?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "ripr.toml",
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
    )?;
    write(
        "package.json",
        "{\"name\":\"d\",\"version\":\"1.0.0\",\"devDependencies\":{\"vitest\":\"1\"}}\n",
    )?;
    write("src/add.ts", SOURCE)?;
    write("src/add.test.ts", TEST)?;
    let deep = format!(
        "export const z = {}1{};\n",
        "(".repeat(DEPTH),
        ")".repeat(DEPTH)
    );
    write("lib/deep.ts", &deep)?;
    if with_link {
        std::os::unix::fs::symlink("../lib", root.join("src/alias"))
            .map_err(|error| format!("symlink src/alias: {error}"))?;
        let meta = std::fs::symlink_metadata(root.join("src/alias"))
            .map_err(|error| format!("stat src/alias: {error}"))?;
        if !meta.file_type().is_symlink() {
            return Err("fixture: src/alias is not a symlink".to_string());
        }
    }
    write("diff.patch", DIFF)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("diff.patch"))
        .args(["--mode", "fast", "--format", "json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let _ = std::fs::remove_dir_all(&root);
    if !output.status.success() {
        return Err(format!(
            "ripr check failed with {}:\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| format!("parse json: {error}"))
}

fn has_changed_owner_finding(report: &serde_json::Value) -> bool {
    report["findings"].as_array().is_some_and(|findings| {
        findings
            .iter()
            .any(|f| f.to_string().contains("src/add.ts"))
    })
}

/// Control: without the link, the deep file never reaches the alias scan and
/// the check completes with a finding for the changed owner.
#[test]
fn a_deep_file_without_a_directory_link_completes() -> Result<(), String> {
    let report = check_with_alias(false)?;
    assert!(has_changed_owner_finding(&report), "{report}");
    Ok(())
}

/// The directory link sends every indexed file, the deep one included,
/// through the alias scan; that parse is now budget-guarded, so the check
/// completes instead of aborting on a stack overflow.
#[test]
fn a_deep_file_beside_a_directory_link_completes_instead_of_aborting() -> Result<(), String> {
    let report = check_with_alias(true)?;
    assert!(has_changed_owner_finding(&report), "{report}");
    Ok(())
}
