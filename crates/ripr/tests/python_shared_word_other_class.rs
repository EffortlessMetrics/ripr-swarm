//! A changed Python method is not credited by a test of another class that has
//! a method of the same name and shares a word with the changed line, nor by a
//! word that only names a local of the method (#23131).
//!
//! Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// `Seq.rows` with the changed condition on line 9.
fn lib(condition: &str) -> String {
    format!(
        "class Seq:\n    def __init__(self, count):\n        self.count = count\n\n    def rows(self, steps):\n        out = []\n        for idx, step in enumerate(steps):\n            size = len(step)\n            if {condition}:\n                out.append(step)\n        return out\n\n\ndef make():\n    return Seq(6)\n"
    )
}

/// The class ripr gives the edit of `old` to `new` with these test files.
fn class_of(label: &str, old: &str, new: &str, tests: &[(&str, &str)]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-py-shared-word-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['python']\n")?;
    write_file(root, "lib.py", &lib(new))?;
    write_file(
        root,
        "other.py",
        "class Graph:\n    def rows(self, steps):\n        return steps\n",
    )?;
    for (path, text) in tests {
        write_file(root, path, text)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/lib.py b/lib.py\n--- a/lib.py\n+++ b/lib.py\n@@ -8,3 +8,3 @@\n             size = len(step)\n-            if {old}:\n+            if {new}:\n                 out.append(step)\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let finding = &report["findings"][0];
    assert_eq!(
        finding["related_tests"].as_array().map(Vec::len),
        Some(1),
        "{label}: {finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: no class in {report}"))
}

/// A test that compares what another class's `rows` returns.
fn other_class_test(word: &str) -> String {
    format!(
        "from other import Graph\n\n\ndef test_rows():\n    assert Graph().rows([{{\"{word}\": 1}}]) == [{{\"{word}\": 1}}]\n"
    )
}

#[test]
fn a_test_of_another_class_is_not_credited_by_a_shared_word() -> Result<(), String> {
    for (label, old, new, word) in [
        ("loop-name", "idx > 5", "idx >= 5", "idx"),
        ("local", "size > 5", "size >= 5", "size"),
        ("self-field", "self.count > 5", "self.count >= 5", "count"),
        ("item-field", "step.kind > 5", "step.kind >= 5", "kind"),
        ("key", "step[\"kind\"] > 5", "step[\"kind\"] >= 5", "kind"),
        (
            "called-name",
            "width(step) > 5",
            "width(step) >= 5",
            "width",
        ),
        ("constant", "idx > LIMIT", "idx >= LIMIT", "LIMIT"),
    ] {
        let test = other_class_test(word);
        let class = class_of(label, old, new, &[("tests/test_rows.py", &test)])?;
        assert_eq!(class, "weakly_exposed", "{label}");
    }
    Ok(())
}

#[test]
fn a_test_tied_to_the_class_keeps_its_credit() -> Result<(), String> {
    for (label, imports, build) in [
        ("module", "from lib import make", "make()"),
        (
            "class",
            "from lib import Seq\nfrom other import wrap",
            "wrap(Seq)",
        ),
    ] {
        let test = format!(
            "{imports}\n\n\ndef test_rows():\n    seq = {build}\n    out = seq.rows([1])\n    assert out[0][\"kind\"] == 1\n"
        );
        let tests = [("tests/test_rows.py", test.as_str())];
        let class = class_of(label, "step.kind > 5", "step.kind >= 5", &tests)?;
        assert_eq!(class, "exposed", "{label}");
    }
    Ok(())
}

/// `size` is a local of `Seq.rows`; what the test calls `size` is its own.
#[test]
fn the_name_of_a_local_of_the_changed_method_is_not_observed() -> Result<(), String> {
    for (label, check) in [
        (
            "own-local",
            "size = 3\n    seq.rows([\"a\"])\n    assert size == 3",
        ),
        (
            "other-call",
            "seq.rows([\"a\"])\n    assert summary([\"a\"]) == {\"size\": 1}",
        ),
    ] {
        let test = format!(
            "from lib import make\nfrom other import summary\n\n\ndef test_rows():\n    seq = make()\n    {check}\n"
        );
        let tests = [("tests/test_rows.py", test.as_str())];
        let class = class_of(label, "size > 5", "size >= 5", &tests)?;
        assert_eq!(class, "weakly_exposed", "{label}");
    }
    Ok(())
}
