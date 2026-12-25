//! `self.assertTrue` on a class whose name is handed on as a value is not
//! unittest's stock method for certain (#17880 part B, RIPR-SPEC-0028). A
//! helper that receives the class object (`helpers.soften(T)`, or the same
//! for a same-file mixin) can install its own lenient `assertTrue` on it, so
//! the changed boundary read `exposed` on a test that passes before and
//! after the edit. Such a class keeps `weakly_exposed`; naming the class as
//! a base, constructing it, reading a plain attribute or `super(T, self)`
//! keeps `exposed`.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const SOURCE: &str = "def is_adult(age):\n    return age > 18\n";

const DIFF: &str = "diff --git a/src/ages.py b/src/ages.py
--- a/src/ages.py
+++ b/src/ages.py
@@ -1,2 +1,2 @@
 def is_adult(age):
-    return age >= 18
+    return age > 18
";

const HELPERS: &str = "def _lenient(self, value, msg=None):
    return None


def soften(cls):
    for suffix in (\"True\", \"False\"):
        setattr(cls, \"assert\" + suffix, _lenient)
    return cls
";

const HEAD: &str = "import unittest
from unittest import TestCase

from src.ages import is_adult
from tests import helpers
";

const BOUNDARY: &str = "    def test_boundary(self):
        self.assertTrue(is_adult(18))
        self.assertFalse(is_adult(17))
";

fn workspace(label: &str, test: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-patched-class-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("src/__init__.py", ""),
        ("tests/__init__.py", ""),
        ("src/ages.py", SOURCE),
        ("tests/helpers.py", HELPERS),
        ("tests/test_ages.py", test),
        ("change.diff", DIFF),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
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

fn classes_for(label: &str, test: &str) -> Result<Vec<String>, String> {
    let root = workspace(label, test)?;
    let classes = finding_classes(&root);
    let _ = fs::remove_dir_all(&root);
    classes
}

/// Each file hands the test class, or a same-file base of it, to a helper
/// that replaces `assertTrue` and `assertFalse`. The native test passes on
/// the old and the new `is_adult` for every one.
#[test]
fn a_class_handed_on_as_a_value_does_not_keep_stock_assert_receivers() -> Result<(), String> {
    let cases = [
        (
            "class-after-definition",
            format!(
                "{HEAD}\n\nclass AgeChecks(TestCase):\n{BOUNDARY}\n\nhelpers.soften(AgeChecks)\n"
            ),
        ),
        (
            "mixin",
            format!(
                "{HEAD}\n\nclass Mixin:\n    pass\n\n\nhelpers.soften(Mixin)\n\n\nclass AgeChecks(Mixin, TestCase):\n{BOUNDARY}"
            ),
        ),
        (
            "mixin-in-comprehension",
            format!(
                "{HEAD}\n\nclass Mixin:\n    pass\n\n\n[helpers.soften(cls) for cls in (Mixin,)]\n\n\nclass AgeChecks(Mixin, TestCase):\n{BOUNDARY}"
            ),
        ),
        (
            "class-decorator",
            format!("{HEAD}\n\n@helpers.soften\nclass AgeChecks(TestCase):\n{BOUNDARY}"),
        ),
        (
            "type-of-self",
            format!(
                "{HEAD}\n\nclass AgeChecks(TestCase):\n    def setUp(self):\n        helpers.soften(type( self ))\n\n{BOUNDARY}"
            ),
        ),
        (
            "type-of-self-across-lines",
            format!(
                "{HEAD}\n\nclass AgeChecks(TestCase):\n    def setUp(self):\n        helpers.soften(type(\n            self\n        ))\n\n{BOUNDARY}"
            ),
        ),
        (
            "dunder-class",
            format!(
                "{HEAD}\n\nclass AgeChecks(TestCase):\n    def setUp(self):\n        helpers.soften(self.__class__)\n\n{BOUNDARY}"
            ),
        ),
        (
            "mixin-inside-another-base-expression",
            format!(
                "{HEAD}\n\nclass Mixin:\n    pass\n\n\nclass Other(helpers.soften(Mixin)):\n    pass\n\n\nclass AgeChecks(Mixin, TestCase):\n{BOUNDARY}"
            ),
        ),
    ];
    for (label, test) in cases {
        let classes = classes_for(label, &test)?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: the class object reaches a helper that may replace assertTrue; \
                 expected one weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Controls: the class name is used only where nothing receives the class
/// object. The native test passes on the old `is_adult` and stops passing on
/// the new one.
#[test]
fn a_class_named_without_being_handed_on_keeps_stock_assert_receivers() -> Result<(), String> {
    let cases = [
        (
            "plain",
            format!("{HEAD}\n\nclass AgeChecks(TestCase):\n{BOUNDARY}"),
        ),
        (
            "mixin-as-base-and-attribute",
            format!(
                "{HEAD}\n\nclass Mixin:\n    LIMIT = 18\n\n\nclass AgeChecks(Mixin, TestCase):\n    def setUp(self):\n        self.limit = Mixin.LIMIT\n\n{BOUNDARY}"
            ),
        ),
        (
            "super-and-construction",
            format!(
                "{HEAD}\n\nclass AgeChecks(TestCase):\n    def setUp(self):\n        super(AgeChecks, self).setUp()\n\n{BOUNDARY}\n\ndef load_tests(loader, tests, pattern):\n    return unittest.TestSuite([AgeChecks(\"test_boundary\")])\n"
            ),
        ),
        (
            "comment-and-docstring",
            format!(
                "{HEAD}\n\nclass AgeChecks(TestCase):\n    \"\"\"AgeChecks pins the boundary.\"\"\"\n\n    # AgeChecks is the only case here\n{BOUNDARY}"
            ),
        ),
        (
            "unittest-skip-decorator",
            format!(
                "{HEAD}\n\n@unittest.skipIf(False, \"never skipped\")\nclass AgeChecks(TestCase):\n{BOUNDARY}"
            ),
        ),
    ];
    for (label, test) in cases {
        let classes = classes_for(label, &test)?;
        if classes != ["exposed"] {
            return Err(format!(
                "{label}: nothing receives the class object and the assertions pin the boundary; \
                 expected one exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}
