//! RIPR-SPEC-0028 / #18097: a deleted decorator line of a live function or
//! method is a base-side record that abstains with `decorator_indirection`,
//! never "no changed behavior".

#![cfg(feature = "lang-python")]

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

/// Runs `ripr check --diff` over one candidate `app.py`, one test module and
/// one diff, in the given format.
fn check(app_new: &str, test: &str, diff: &str, format: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-python-deleted-decorator-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['python']\n")?;
    write_file(root, "app.py", app_new)?;
    write_file(root, "tests/test_app.py", test)?;
    write_file(root, "change.diff", diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", format, "--root"])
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
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn findings(report: &Value) -> Result<&Vec<Value>, String> {
    report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))
}

fn has_evidence(finding: &Value, expected: &str) -> bool {
    finding["evidence"]
        .as_array()
        .is_some_and(|lines| lines.iter().any(|line| line.as_str() == Some(expected)))
}

/// The CTFd repro from #18097: `@admins_only` removed from `delete_flag`.
const ADMIN_APP_NEW: &str = "def admins_only(f):\n    def w(*a, is_admin=False, **k):\n        if not is_admin:\n            raise PermissionError(\"403\")\n        return f(*a, **k)\n    return w\n\ndef delete_flag(flag_id):\n    return {\"success\": True}\n";
const ADMIN_TEST: &str = "import pytest\nfrom app import delete_flag\n\ndef test_non_admin_forbidden():\n    with pytest.raises(PermissionError):\n        delete_flag(1)\n";
const ADMIN_DIFF: &str = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -7,4 +7,3 @@ def admins_only(f):\n \n-@admins_only\n def delete_flag(flag_id):\n     return {\"success\": True}\n";

#[test]
fn a_deleted_permission_decorator_abstains_on_its_function() -> Result<(), String> {
    let json = check(ADMIN_APP_NEW, ADMIN_TEST, ADMIN_DIFF, "json")?;
    let report: Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let outcome = &report["analysis_outcome"]["outcome"];
    assert_ne!(outcome["kind"], "no_behavioral_candidates", "{report}");
    assert_eq!(outcome["counts"]["probe_count"], 1, "{report}");
    let findings = findings(&report)?;
    assert_eq!(findings.len(), 1, "one deleted decorator: {report}");
    let finding = &findings[0];
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert_eq!(finding["source_currentness"], "base_deleted", "{finding}");
    assert_eq!(
        finding["static_limit_kind"], "decorator_indirection",
        "{finding}"
    );
    assert_eq!(
        finding["probe"]["owner"], "python:app.py::delete_flag",
        "{finding}"
    );
    assert_eq!(finding["probe"]["line"], 8, "{finding}");
    assert_eq!(finding["base_line"], 8, "{finding}");
    assert!(
        has_evidence(
            finding,
            "static_limit decorator_indirection: removed `admins_only`"
        ),
        "{finding}"
    );

    let human = check(ADMIN_APP_NEW, ADMIN_TEST, ADMIN_DIFF, "human-full")?;
    assert!(
        !human.contains("No findings: ripr checked no changed behavior"),
        "{human}"
    );
    assert!(!human.contains("no_behavioral_candidates"), "{human}");
    Ok(())
}

/// A multi-line decorator removed from a method is one record on the
/// method; a decorated function deleted whole takes its decorator with it and
/// lends no record to the function that follows.
#[test]
fn a_deleted_method_decorator_is_one_record_and_a_deleted_function_lends_none() -> Result<(), String>
{
    let app_new = "def retry(n):\n    return lambda f: f\n\n\nclass Flags:\n    def delete(self, flag_id):\n        return {\"success\": True}\n\n\ndef keep(x):\n    return x + 1\n";
    let test = "from app import Flags, keep\n\ndef test_delete():\n    assert Flags().delete(1) == {\"success\": True}\n\ndef test_keep():\n    assert keep(1) == 2\n";
    let diff = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -4,14 +4,8 @@ def retry(n):\n \n class Flags:\n-    @retry(\n-        3,\n-    )\n     def delete(self, flag_id):\n         return {\"success\": True}\n \n \n-@retry(2)\n-def gone(x):\n-    return x\n def keep(x):\n     return x + 1\n";
    let json = check(app_new, test, diff, "json")?;
    let report: Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let findings = findings(&report)?;
    assert_eq!(findings.len(), 1, "one record, on the method: {report}");
    let finding = &findings[0];
    assert_eq!(
        finding["probe"]["owner"], "python:app.py::Flags.delete",
        "{finding}"
    );
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert_eq!(finding["source_currentness"], "base_deleted", "{finding}");
    assert!(
        has_evidence(
            finding,
            "static_limit decorator_indirection: removed `retry`"
        ),
        "{finding}"
    );
    Ok(())
}

/// One decorator removed from a stack names only that decorator, without a
/// trailing comment; the record stays a non-actionable abstention. A class
/// decorator removed from a class is out of scope and adds no record.
#[test]
fn a_stacked_decorator_names_itself_and_a_class_decorator_adds_no_record() -> Result<(), String> {
    let app_new = "def admins_only(f):\n    return f\n\n\ndef logged(f):\n    return f\n\n\n@logged\ndef delete_flag(flag_id):\n    return {\"success\": True}\n\n\nclass Flags:\n    pass\n";
    let test = "from app import Flags, delete_flag\n\ndef test_delete():\n    assert delete_flag(1) == {\"success\": True}\n\ndef test_flags():\n    assert Flags() is not None\n";
    let diff = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -7,11 +7,9 @@ def logged(f):\n \n \n-@admins_only  # auth\n @logged\n def delete_flag(flag_id):\n     return {\"success\": True}\n \n \n-@dataclass\n class Flags:\n     pass\n";
    let json = check(app_new, test, diff, "json")?;
    let report: Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let findings = findings(&report)?;
    assert_eq!(findings.len(), 1, "only the function decorator: {report}");
    let finding = &findings[0];
    assert_eq!(
        finding["probe"]["owner"], "python:app.py::delete_flag",
        "{finding}"
    );
    assert_eq!(finding["classification"], "static_unknown", "{finding}");
    assert_eq!(finding["source_currentness"], "base_deleted", "{finding}");
    assert!(
        has_evidence(
            finding,
            "static_limit decorator_indirection: removed `admins_only`"
        ),
        "{finding}"
    );
    assert_eq!(finding["suggested_next_action"], "", "{finding}");
    Ok(())
}
