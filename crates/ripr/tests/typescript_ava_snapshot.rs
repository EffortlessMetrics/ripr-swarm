//! AVA `t.snapshot(value)` reads as a snapshot check (#17566).
//!
//! Before, `t.snapshot` was not an assertion ripr recognized: the related
//! test read as oracle `unknown` and the advice asked for a Jest `toBe`.
//! It now reads `snapshot` / medium with the snapshot limitation, exactly as
//! an unresolved `toMatchSnapshot()` does. The stored `.snap` is not read,
//! so the reading is never strong and the finding stays `weakly_exposed`
//! even with a snapshot file beside the test. Every case runs `ripr check`,
//! the production path.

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

fn write_file(root: &Path, relative: &str, contents: &[u8]) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

const OWNER: &str =
    "export function render(name: string) {\n  return { tag: 'div', text: `Hi ${name}` };\n}\n";
const DIFF: &str = "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,3 +1,3 @@\n export function render(name: string) {\n-  return { tag: 'div', text: `Hello ${name}` };\n+  return { tag: 'div', text: `Hi ${name}` };\n }\n";

/// The `render` finding of a check over `OWNER` with one test file whose
/// runner import is `runner` and whose test body is `body`.
fn render_finding(
    label: &str,
    runner: &str,
    body: &str,
    extra: &[(&str, &[u8])],
) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-ava-snapshot-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(
        root,
        "ripr.toml",
        b"[languages]\nenabled = ['typescript']\n",
    )?;
    write_file(root, "src/lib.ts", OWNER.as_bytes())?;
    let test = format!(
        "import test from '{runner}';\nimport {{ render }} from '../src/lib';\n\ntest('render snapshot', (t) => {{\n  {body}\n}});\n"
    );
    write_file(root, "tests/lib.test.ts", test.as_bytes())?;
    for (relative, contents) in extra {
        write_file(root, relative, contents)?;
    }
    write_file(root, "change.diff", DIFF.as_bytes())?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{label}: check output is not JSON: {error}"))?;
    report["findings"]
        .as_array()
        .and_then(|findings| {
            findings.iter().find(|finding| {
                finding["probe"]["owner"]
                    .as_str()
                    .is_some_and(|owner| owner.ends_with("::render"))
            })
        })
        .cloned()
        .ok_or_else(|| format!("{label}: no finding for `render` in {report}"))
}

/// `(oracle_kind, oracle_strength)` of the one related test.
fn related_oracle(label: &str, finding: &Value) -> Result<(String, String), String> {
    let tests = finding["related_tests"]
        .as_array()
        .ok_or_else(|| format!("{label}: no related tests in {finding}"))?;
    let [test] = tests.as_slice() else {
        return Err(format!("{label}: expected one related test in {finding}"));
    };
    let text = |member: &str| test[member].as_str().unwrap_or_default().to_string();
    Ok((text("oracle_kind"), text("oracle_strength")))
}

const LIMITATION: &str = "typescript_snapshot_discriminator_unresolved";

#[test]
fn ava_snapshot_reads_as_a_medium_snapshot_check() -> Result<(), String> {
    for (label, body) in [
        ("plain", "t.snapshot(render('bo'));"),
        ("with a label", "t.snapshot(render('bo'), 'greeting');"),
    ] {
        let finding = render_finding(label, "ava", body, &[])?;
        assert_eq!(
            related_oracle(label, &finding)?,
            ("snapshot".to_string(), "medium".to_string()),
            "{label}: {finding}"
        );
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{label}: {finding}"
        );
        let text = finding.to_string();
        assert!(text.contains(LIMITATION), "{label}: {text}");
        assert!(text.contains("t.snapshot"), "{label}: {text}");
        // The label is not an expected value, and the advice is not Jest's.
        assert!(
            !text.contains("typescript_oracle_expected"),
            "{label}: {text}"
        );
        assert!(!text.contains("toMatchSnapshot"), "{label}: {text}");
    }
    Ok(())
}

/// The stored snapshot is not read, so files beside the test never make the
/// reading strong. A later change that reads them must replace this control
/// with the rule it implements.
#[test]
fn ava_snapshot_stays_medium_beside_stored_snapshot_files() -> Result<(), String> {
    let report: &[u8] = b"# Snapshot report for `tests/lib.test.ts`\n\n## render snapshot\n\n> Snapshot 1\n\n    {\n      tag: 'div',\n      text: 'Hello bo',\n    }\n";
    let stored: &[u8] = b"AVA Snapshot v3\n\x03\x00not a real snapshot body";
    let finding = render_finding(
        "stored",
        "ava",
        "t.snapshot(render('bo'));",
        &[
            ("tests/snapshots/lib.test.ts.md", report),
            ("tests/snapshots/lib.test.ts.snap", stored),
        ],
    )?;
    assert_eq!(
        related_oracle("stored", &finding)?,
        ("snapshot".to_string(), "medium".to_string()),
        "{finding}"
    );
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    Ok(())
}

/// Controls: the fixture reaches the owner (an exact AVA assertion credits),
/// and `t.snapshot` outside AVA's own `test` keeps its earlier reading.
#[test]
fn only_avas_own_context_reads_a_snapshot() -> Result<(), String> {
    let exact = render_finding("exact", "ava", "t.is(render('bo').text, 'Hi bo');", &[])?;
    assert_eq!(exact["classification"], "exposed", "{exact}");

    for (label, runner, body) in [
        ("tape", "tape", "t.snapshot(render('bo'));"),
        ("no argument", "ava", "render('bo');\n  t.snapshot();"),
    ] {
        let finding = render_finding(label, runner, body, &[])?;
        let text = finding.to_string();
        assert_ne!(finding["classification"], "exposed", "{label}: {text}");
        assert!(
            !text.contains("\"oracle_kind\":\"snapshot\""),
            "{label}: {text}"
        );
        assert!(!text.contains(LIMITATION), "{label}: {text}");
    }
    Ok(())
}
