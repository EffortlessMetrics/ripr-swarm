//! RIPR-SPEC-0028 / #17441, #17400: Django test case classes are collected as
//! unittest tests, and a bare `python -m unittest` route for a Django test
//! module is not presented as a high-confidence verify command.

#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER_NEW: &str = "def decompress(value):\n    if value:\n        return [value[1], value[0]]\n    return [None, None]\n";
const DIFF: &str = "diff --git a/app/widgets.py b/app/widgets.py\n--- a/app/widgets.py\n+++ b/app/widgets.py\n@@ -1,4 +1,4 @@\n def decompress(value):\n     if value:\n-        return [value[0], value[1]]\n+        return [value[1], value[0]]\n     return [None, None]\n";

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

/// One changed owner and one unittest-style test module whose import line and
/// base class vary.
fn finding(import: &str, base: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-python-django-unittest-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['python']\n")?;
    write_file(root, "app/__init__.py", "")?;
    write_file(root, "tests/__init__.py", "")?;
    write_file(root, "app/widgets.py", OWNER_NEW)?;
    write_file(
        root,
        "tests/test_widgets.py",
        &format!(
            "{import}\n\nfrom app.widgets import decompress\n\n\nclass DecompressTests({base}):\n    def test_decompress(self):\n        self.assertIsNotNone(decompress((1, 2)))\n"
        ),
    )?;
    write_file(root, "change.diff", DIFF)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?.clone();
    assert_eq!(finding["probe"]["file"], "app/widgets.py", "{finding}");
    assert_eq!(finding["probe"]["line"], 3, "{finding}");
    Ok(finding)
}

fn evidence_value(finding: &Value, prefix: &str) -> Option<String> {
    finding["evidence"].as_array()?.iter().find_map(|line| {
        line.as_str()
            .and_then(|line| line.strip_prefix(prefix))
            .map(str::to_string)
    })
}

#[test]
fn django_test_case_bases_are_collected_like_test_case() -> Result<(), String> {
    for base in [
        "TestCase",
        "SimpleTestCase",
        "TransactionTestCase",
        "LiveServerTestCase",
    ] {
        let finding = finding(&format!("from django.test import {base}"), base)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{base}: {finding}"
        );
        assert_eq!(
            evidence_value(&finding, "suggested_test_qualified_name: ").as_deref(),
            Some("DecompressTests.test_decompress"),
            "{base}: {finding}"
        );
    }
    // Control: a project base that merely ends with a Django name is not
    // collected, so nothing reaches the owner.
    let lookalike = finding("from helpers import MySimpleTestCase", "MySimpleTestCase")?;
    assert_eq!(lookalike["classification"], "no_static_path", "{lookalike}");
    Ok(())
}

#[test]
fn django_unittest_route_is_low_and_says_why() -> Result<(), String> {
    let django = finding("from django.test import SimpleTestCase", "SimpleTestCase")?;
    assert_eq!(
        evidence_value(&django, "suggested_verify_command: ").as_deref(),
        Some("python -m unittest tests.test_widgets.DecompressTests.test_decompress"),
        "{django}"
    );
    assert_eq!(
        evidence_value(&django, "suggested_verify_command_confidence: ").as_deref(),
        Some("low"),
        "{django}"
    );
    assert!(
        evidence_value(&django, "suggested_verify_django_settings: ")
            .is_some_and(|why| why.contains("DJANGO_SETTINGS_MODULE")),
        "{django}"
    );
    // Control: the same route for a plain unittest module keeps `high`.
    let plain = finding("import unittest", "unittest.TestCase")?;
    assert_eq!(
        evidence_value(&plain, "suggested_verify_command_confidence: ").as_deref(),
        Some("high"),
        "{plain}"
    );
    assert_eq!(
        evidence_value(&plain, "suggested_verify_django_settings: "),
        None,
        "{plain}"
    );
    Ok(())
}
