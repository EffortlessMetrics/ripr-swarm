//! A module beside a test whose name differs only in letter case is not the
//! module the test imports (#16385). CPython matches `import helper` against
//! the directory listing exactly on every platform, so `tests/Helper.py`
//! does not satisfy it; a case-insensitive host's file probe would say it
//! does. The row reads the same on every platform: the bare-import guard
//! that withholds `no_assertion` ignores the case variant and still applies
//! to an exactly spelled sibling.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

fn workspace(label: &str, sibling: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-case-sibling-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let files = [
        ("src/calc.py", "def add(a, b):\n    return a - b\n"),
        (
            "tests/test_calc.py",
            "import helper\nfrom src.calc import add\n\n\ndef test_add():\n    add(1, 2)\n",
        ),
        (sibling, "X = 1\n"),
        (
            "change.diff",
            "diff --git a/src/calc.py b/src/calc.py\nindex 0000000..1111111 100644\n--- a/src/calc.py\n+++ b/src/calc.py\n@@ -1,2 +1,2 @@\n def add(a, b):\n-    return a + b\n+    return a - b\n",
        ),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

/// The `miss` value of every related-test row, from the JSON report.
fn row_misses(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    let mut misses = Vec::new();
    let mut rows = 0usize;
    collect_rows(&report, &mut rows, &mut misses);
    if rows == 0 {
        return Err(format!("no related-test row was produced:\n{stdout}"));
    }
    Ok(misses)
}

fn collect_rows(value: &serde_json::Value, rows: &mut usize, misses: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::Array(related)) = map.get("related_tests") {
                for row in related {
                    *rows += 1;
                    if let Some(miss) = row.get("miss").and_then(serde_json::Value::as_str) {
                        misses.push(miss.to_string());
                    }
                }
            }
            for child in map.values() {
                collect_rows(child, rows, misses);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_rows(item, rows, misses);
            }
        }
        _ => {}
    }
}

#[test]
fn a_case_variant_sibling_does_not_withhold_no_assertion() -> Result<(), String> {
    let root = workspace("variant", "tests/Helper.py")?;
    let misses = row_misses(&root)?;
    let _ = fs::remove_dir_all(&root);
    if !misses.iter().any(|miss| miss == "no_assertion") {
        return Err(format!(
            "`tests/Helper.py` is not the `helper` the test imports; expected no_assertion, got {misses:?}"
        ));
    }
    Ok(())
}

/// Control: the exactly spelled module is test support ripr cannot read,
/// so the row keeps no reason.
#[test]
fn an_exactly_spelled_sibling_still_withholds_no_assertion() -> Result<(), String> {
    let root = workspace("exact", "tests/helper.py")?;
    let misses = row_misses(&root)?;
    let _ = fs::remove_dir_all(&root);
    if misses.iter().any(|miss| miss == "no_assertion") {
        return Err(format!(
            "an importable `tests/helper.py` must withhold no_assertion, got {misses:?}"
        ));
    }
    Ok(())
}
