//! An installed package name is the owner's only while no other workspace
//! file can answer to it (#17879, RIPR-SPEC-0028).
//!
//! #17534 credits a sibling project's test that imports `liba.core`, the
//! installed name of `svc/a/liba/core.py`. The importing project can put a
//! directory of its own ahead of the install on `sys.path` (a pytest
//! `pythonpath` entry, a `conftest.py` that inserts a vendor directory) and
//! ship its own `liba/core.py` there. Its test then loads that copy and
//! passes whatever the owner does. Such a directory is named in
//! configuration or computed at run time, so any other file whose path ends
//! with the name withholds the credit.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const PROJECT: &str = "[project]\nname = \"p\"\nversion = \"0.1.0\"\n";
const OWNER: &str = "def limit(n):\n    return n > 11\n";
const RIVAL: &str = "def limit(n):\n    return n > 10 or n > 99\n";
const TEST: &str = "from liba.core import limit\n\n\ndef test_limit():\n    assert limit(10) == False\n    assert limit(11) == True\n";
const DIFF: &str = "diff --git a/svc/a/liba/core.py b/svc/a/liba/core.py
index 0000000..1111111 100644
--- a/svc/a/liba/core.py
+++ b/svc/a/liba/core.py
@@ -1,2 +1,2 @@
 def limit(n):
-    return n > 10
+    return n > 11
";

/// Files of the workspace beyond the owner project and the sibling test.
type Extra<'a> = &'a [(&'a str, &'a str)];

fn classes_for(label: &str, extra: Extra<'_>) -> Result<Vec<String>, String> {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-py-installed-rival-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    let base: [(&str, &str); 6] = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("change.diff", DIFF),
        ("svc/a/pyproject.toml", PROJECT),
        ("svc/a/liba/__init__.py", ""),
        ("svc/a/liba/core.py", OWNER),
        ("svc/b/tests/test_core.py", TEST),
    ];
    for (path, text) in base.iter().chain(extra) {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("mkdir {parent:?}: {error}"))?;
        }
        fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))?;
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

/// In each workspace `cd svc/b && pytest`, with `svc/a` importable as the
/// install would make it, loads the importing project's own copy and passes
/// on the old and on the new `limit`.
#[test]
fn a_same_named_file_under_another_directory_withholds_the_installed_name() -> Result<(), String> {
    let cases: [(&str, Extra<'_>); 4] = [
        (
            "pytest-pythonpath",
            &[
                (
                    "svc/b/pyproject.toml",
                    "[tool.pytest.ini_options]\npythonpath = [\"lib\"]\n",
                ),
                ("svc/b/lib/liba/__init__.py", ""),
                ("svc/b/lib/liba/core.py", RIVAL),
            ],
        ),
        (
            "conftest-vendor-directory",
            &[
                ("svc/b/pyproject.toml", PROJECT),
                (
                    "svc/b/conftest.py",
                    "import os\nimport sys\n\nsys.path.insert(0, os.path.join(os.path.dirname(__file__), \"_vendor\"))\n",
                ),
                ("svc/b/_vendor/liba/__init__.py", ""),
                ("svc/b/_vendor/liba/core.py", RIVAL),
            ],
        ),
        (
            "rival-is-a-package",
            &[
                (
                    "svc/b/pyproject.toml",
                    "[tool.pytest.ini_options]\npythonpath = [\"lib\"]\n",
                ),
                ("svc/b/lib/liba/__init__.py", ""),
                ("svc/b/lib/liba/core/__init__.py", RIVAL),
            ],
        ),
        (
            "rival-outside-both-projects",
            &[
                ("svc/b/pyproject.toml", PROJECT),
                ("third_party/liba/__init__.py", ""),
                ("third_party/liba/core.py", RIVAL),
            ],
        ),
    ];
    for (label, extra) in cases {
        let classes = classes_for(label, extra)?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: another file may answer to `liba.core`, so the sibling test \
                 does not identify the owner; expected one weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Controls: nothing else answers to `liba.core`, so the sibling test loads
/// the owner. Each native run passes on the old `limit` and stops passing on
/// the new one.
#[test]
fn an_installed_name_no_other_file_ends_with_keeps_its_credit() -> Result<(), String> {
    let cases: [(&str, Extra<'_>); 3] = [
        ("no-rival", &[("svc/b/pyproject.toml", PROJECT)]),
        (
            "other-package-same-module-name",
            &[
                ("svc/b/pyproject.toml", PROJECT),
                ("svc/b/lib/other/__init__.py", ""),
                ("svc/b/lib/other/core.py", RIVAL),
            ],
        ),
        (
            "package-name-is-only-a-suffix",
            &[
                ("svc/b/pyproject.toml", PROJECT),
                ("svc/b/lib/xliba/__init__.py", ""),
                ("svc/b/lib/xliba/core.py", RIVAL),
            ],
        ),
    ];
    for (label, extra) in cases {
        let classes = classes_for(label, extra)?;
        if classes != ["exposed"] {
            return Err(format!(
                "{label}: only the owner answers to `liba.core`; \
                 expected one exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}
