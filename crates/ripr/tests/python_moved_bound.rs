//! A moved threshold constant is noticed by an input between the old and
//! the new constant (#18250, RIPR-SPEC-0028).
//!
//! `score >= 70` -> `score >= 71` gives different results only for
//! `score == 70`. The boundary rule named the new constant as the
//! discriminating input, so a test at 71 (which passes on both versions)
//! read `exposed` and the test at 70 (which catches the edit) read
//! `weakly_exposed`. An operator edit keeps the equality rule.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// One probe: label, old condition, new condition, the test's argument, the
/// value the old code returns for it, and the expected class.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn classes_for(row: &Row) -> Result<Vec<String>, String> {
    let (label, old, new, argument, value, _) = *row;
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-py-moved-bound-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let source =
        format!("def grade(score):\n    if {new}:\n        return \"pass\"\n    return \"fail\"\n");
    let diff = format!(
        "diff --git a/src/grade.py b/src/grade.py\n--- a/src/grade.py\n+++ b/src/grade.py\n@@ -1,3 +1,3 @@\n def grade(score):\n-    if {old}:\n+    if {new}:\n         return \"pass\"\n"
    );
    let test = format!(
        "from grade import grade\n\n\ndef test_grade():\n    assert grade({argument}) == \"{value}\"\n"
    );
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        ),
        ("src/grade.py", source.as_str()),
        ("tests/test_grade.py", test.as_str()),
        ("change.diff", diff.as_str()),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let classes = finding_classes(&root);
    let _ = fs::remove_dir_all(&root);
    classes
}

/// The class of every finding, from the JSON report.
fn finding_classes(root: &Path) -> Result<Vec<String>, String> {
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
    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("no findings array:\n{stdout}"))?;
    Ok(findings
        .iter()
        .filter_map(|finding| finding.get("classification"))
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect())
}

/// Each `exposed` row's native test passes on the old line and stops
/// passing on the new one; each `weakly_exposed` row's test passes on both.
#[test]
fn a_moved_constant_is_noticed_only_between_the_old_and_the_new_bound() -> Result<(), String> {
    let rows: [Row; 24] = [
        (
            "inclusive-lower-at-old-bound",
            "score >= 70",
            "score >= 71",
            "70",
            "pass",
            "exposed",
        ),
        (
            "inclusive-lower-at-new-bound",
            "score >= 70",
            "score >= 71",
            "71",
            "pass",
            "weakly_exposed",
        ),
        (
            "inclusive-lower-below-both",
            "score >= 70",
            "score >= 71",
            "69",
            "fail",
            "weakly_exposed",
        ),
        (
            "strict-lower-at-new-bound",
            "score > 70",
            "score > 71",
            "71",
            "pass",
            "exposed",
        ),
        (
            "strict-lower-at-old-bound",
            "score > 70",
            "score > 71",
            "70",
            "fail",
            "weakly_exposed",
        ),
        (
            "strict-upper-at-old-bound",
            "score < 70",
            "score < 71",
            "70",
            "fail",
            "exposed",
        ),
        (
            "strict-upper-at-new-bound",
            "score < 70",
            "score < 71",
            "71",
            "fail",
            "weakly_exposed",
        ),
        (
            "inclusive-upper-at-new-bound",
            "score <= 70",
            "score <= 71",
            "71",
            "fail",
            "exposed",
        ),
        (
            "inclusive-upper-at-old-bound",
            "score <= 70",
            "score <= 71",
            "70",
            "pass",
            "weakly_exposed",
        ),
        (
            "bound-moved-down-between",
            "score >= 70",
            "score >= 60",
            "65",
            "fail",
            "exposed",
        ),
        (
            "bound-moved-down-at-old",
            "score >= 70",
            "score >= 60",
            "70",
            "pass",
            "weakly_exposed",
        ),
        (
            "wide-move-inside-range",
            "score >= 70",
            "score >= 80",
            "75",
            "pass",
            "exposed",
        ),
        (
            "float-bound-between",
            "score >= 0.5",
            "score >= 0.75",
            "0.6",
            "pass",
            "exposed",
        ),
        (
            "float-bound-at-new",
            "score >= 0.5",
            "score >= 0.75",
            "0.75",
            "pass",
            "weakly_exposed",
        ),
        (
            "negative-bound-at-old",
            "score >= -5",
            "score >= -3",
            "-5",
            "pass",
            "exposed",
        ),
        (
            "negative-bound-at-new",
            "score >= -5",
            "score >= -3",
            "-3",
            "pass",
            "weakly_exposed",
        ),
        (
            "constant-on-the-left-at-old",
            "70 <= score",
            "71 <= score",
            "70",
            "pass",
            "exposed",
        ),
        (
            "constant-on-the-left-at-new",
            "70 <= score",
            "71 <= score",
            "71",
            "pass",
            "weakly_exposed",
        ),
        (
            // `> 70` and `>= 71` agree on every integer: a rewrite, which
            // keeps the equality rule (the test pins the bound the new line
            // draws). Only a call between the bounds separates the two.
            "integer-rewrite-at-new",
            "score > 70",
            "score >= 71",
            "71",
            "pass",
            "exposed",
        ),
        (
            "integer-rewrite-off-bound",
            "score > 70",
            "score >= 71",
            "75",
            "pass",
            "weakly_exposed",
        ),
        (
            "integer-rewrite-between",
            "score > 70",
            "score >= 71",
            "70.5",
            "pass",
            "exposed",
        ),
        (
            "operator-and-bound-edit-at-old",
            "score >= 70",
            "score > 71",
            "70",
            "pass",
            "exposed",
        ),
        (
            "operator-edit-at-equality",
            "score > 70",
            "score >= 70",
            "70",
            "fail",
            "exposed",
        ),
        (
            "operator-edit-off-equality",
            "score > 70",
            "score >= 70",
            "71",
            "pass",
            "weakly_exposed",
        ),
    ];
    let mut wrong = Vec::new();
    for row in &rows {
        let classes = classes_for(row)?;
        if classes != [row.5] {
            wrong.push(format!(
                "{}: `{}` -> `{}` with grade({}): expected one {} finding, got {classes:?}",
                row.0, row.1, row.2, row.3, row.5
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
