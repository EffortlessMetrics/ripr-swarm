//! #19522: skip the changed throw on one-line exported owners by file line, not line text.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn read_classification(
    label: &str,
    owner: &str,
    diff: &str,
    test_body: &str,
) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-one-line-throw-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"probe","type":"module","scripts":{"test":"node --test"}}"#,
    )?;
    write_file(root, "src/parse.mjs", owner)?;
    write_file(
        root,
        "test/parse.test.mjs",
        &format!(
            "import {{ test }} from 'node:test';\nimport assert from 'node:assert';\nimport {{ parse }} from '../src/parse.mjs';\n\n{test_body}\n"
        ),
    )?;
    write_file(root, "change.diff", diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited {}:\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("{label}: json: {e}"))?;
    json.get("findings")
        .and_then(|findings| findings.as_array())
        .and_then(|findings| findings.first())
        .and_then(|finding| finding.get("classification"))
        .and_then(|class| class.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: missing finding classification in {json}"))
}

#[test]
fn one_line_export_message_change_reads_exposed_when_the_test_pins_new() -> Result<(), String> {
    let owner = "export function parse() { throw new Error('new'); }\n";
    let diff = "diff --git a/src/parse.mjs b/src/parse.mjs\n--- a/src/parse.mjs\n+++ b/src/parse.mjs\n@@ -1 +1 @@\n-export function parse() { throw new Error('old'); }\n+export function parse() { throw new Error('new'); }\n";
    let test = "test('parse throws new', () => {\n  assert.throws(() => parse(), { message: 'new' });\n});";
    let class = read_classification("exposed-new", owner, diff, test)?;
    assert_eq!(class, "exposed", "expected exposed, got {class}");
    Ok(())
}

#[test]
fn one_line_export_with_two_throws_on_the_line_stays_weak_for_pinned_old() -> Result<(), String> {
    let owner =
        "export function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }\n";
    let diff = "diff --git a/src/parse.mjs b/src/parse.mjs\n--- a/src/parse.mjs\n+++ b/src/parse.mjs\n@@ -1 +1 @@\n-export function parse(a) { if (a) throw new Error('old'); throw new Error('old'); }\n+export function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }\n";
    let test = "test('parse throws old on true', () => {\n  assert.throws(() => parse(true), { message: 'old' });\n});";
    let class = read_classification("weak-duplicate", owner, diff, test)?;
    assert_eq!(
        class, "weakly_exposed",
        "expected weakly_exposed, got {class}"
    );
    Ok(())
}
