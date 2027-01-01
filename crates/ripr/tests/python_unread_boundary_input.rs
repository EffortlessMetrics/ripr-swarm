//! RIPR-SPEC-0028 / #18095: a changed Python comparison whose only strong
//! related test calls pass a non-literal argument (a constructor or function
//! call) fails closed to `weakly_exposed`, naming the unreadable call, instead
//! of keeping the oracle's `exposed` verdict. Readable inputs keep credit.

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

/// Runs `ripr check --diff --format json` over one candidate `app.py`, one
/// test module and one diff, and returns the single finding.
fn finding(app_new: &str, test: &str, diff: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-python-unread-boundary-{}-{}",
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
        serde_json::from_slice(&output.stdout).map_err(|error| format!("parse report: {error}"))?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    match findings.as_slice() {
        [only] => Ok(only.clone()),
        other => Err(format!(
            "expected one finding, got {}: {report}",
            other.len()
        )),
    }
}

fn text_lines(finding: &Value, field: &str) -> Vec<String> {
    finding[field]
        .as_array()
        .map(|lines| {
            lines
                .iter()
                .filter_map(|line| line.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The healthchecks repro shape from #18095: `>` became `>=` and the only
/// test passes `td(seconds=0.12).total_seconds()`.
const SLOW_APP_NEW: &str = "def is_slow(elapsed, limit=0.1):\n    if elapsed >= limit:\n        return True\n    return False\n";
const SLOW_DIFF: &str = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -1,4 +1,4 @@\n def is_slow(elapsed, limit=0.1):\n-    if elapsed > limit:\n+    if elapsed >= limit:\n         return True\n     return False\n";

#[test]
fn constructor_call_input_fails_closed_naming_the_unread_call() -> Result<(), String> {
    let test = "from datetime import timedelta as td\nfrom app import is_slow\n\n\ndef test_slow():\n    assert is_slow(td(seconds=0.12).total_seconds()) is True\n";
    let finding = finding(SLOW_APP_NEW, test, SLOW_DIFF)?;
    assert_eq!(finding["classification"], "weakly_exposed", "{finding}");
    let missing = text_lines(&finding, "missing").join("\n");
    assert!(
        missing.contains("binds a literal argument")
            && missing.contains("is_slow(td(seconds=0.12).total_seconds())"),
        "the reason must name the unread call: {missing}"
    );
    assert!(
        !text_lines(&finding, "evidence")
            .iter()
            .any(|line| line.starts_with("boundary_activation_unresolved:")),
        "{finding}"
    );
    assert_eq!(finding["suggested_next_action"], "", "{finding}");
    Ok(())
}

#[test]
fn literal_input_at_the_boundary_keeps_exposed() -> Result<(), String> {
    let test =
        "from app import is_slow\n\n\ndef test_at_limit():\n    assert is_slow(0.1) is True\n";
    let finding = finding(SLOW_APP_NEW, test, SLOW_DIFF)?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn literal_default_operands_keep_the_oracle_verdict() -> Result<(), String> {
    let app = "def bulk(q=100):\n    if q >= 100:\n        return 1\n    return 0\n";
    let diff = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -1,4 +1,4 @@\n def bulk(q=100):\n-    if q > 100:\n+    if q >= 100:\n         return 1\n     return 0\n";
    let test = "from app import bulk\n\n\ndef test_default():\n    assert bulk() == 1\n";
    let finding = finding(app, test, diff)?;
    assert_eq!(finding["classification"], "exposed", "{finding}");
    Ok(())
}

#[test]
fn a_readable_list_beside_an_unread_compared_argument_fails_closed() -> Result<(), String> {
    let app =
        "def f(xs, e, limit=0.1):\n    if e >= limit:\n        return True\n    return False\n";
    let diff = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -1,4 +1,4 @@\n def f(xs, e, limit=0.1):\n-    if e > limit:\n+    if e >= limit:\n         return True\n     return False\n";
    let unread = "from datetime import timedelta as td\nfrom app import f\n\n\ndef test_slow():\n    assert f([1, 2], td(seconds=0.12).total_seconds()) is True\n";
    let finding_unread = finding(app, unread, diff)?;
    assert_eq!(
        finding_unread["classification"], "weakly_exposed",
        "{finding_unread}"
    );
    // Control: the same list beside a literal on the boundary keeps credit.
    let read = "from app import f\n\n\ndef test_at_limit():\n    assert f([1, 2], 0.1) is True\n";
    let finding_read = finding(app, read, diff)?;
    assert_eq!(finding_read["classification"], "exposed", "{finding_read}");
    // An attribute of the unread parameter (`e.days`) is unread too.
    let attr_app =
        "def f(xs, e, limit=1):\n    if e.days >= limit:\n        return True\n    return False\n";
    let attr_diff = "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -1,4 +1,4 @@\n def f(xs, e, limit=1):\n-    if e.days > limit:\n+    if e.days >= limit:\n         return True\n     return False\n";
    let attr_test = "from datetime import timedelta as td\nfrom app import f\n\n\ndef test_days():\n    assert f([1, 2], td(days=2)) is True\n";
    let finding_attr = finding(attr_app, attr_test, attr_diff)?;
    assert_eq!(
        finding_attr["classification"], "weakly_exposed",
        "{finding_attr}"
    );
    Ok(())
}

/// #23458: a comment after a changed `if`, `elif` or `while` header is no part
/// of its condition, so the test on the limit keeps its credit and the test
/// away from it still earns none.
#[test]
fn a_comment_after_the_changed_header_leaves_the_reading_alone() -> Result<(), String> {
    let bodies = [
        "    if n > 50:@\n        return n - 5\n    return n\n",
        "    if n < 0:\n        return 0\n    elif n > 50:@\n        return n - 5\n    return n\n",
        "    if n and n > 50:@\n        return n - 5\n    return n\n",
        "    while n > 50:@\n        n -= 5\n    return n\n",
    ];
    let comments = [
        "",
        "  # bulk discount",
        "  # noqa: E501",
        "  # it's the \"bulk\" price: 5 off",
    ];
    for body in bodies {
        for comment in comments {
            let old = format!("def price(n):\n{}", body.replace('@', comment));
            let new = old.replace("> 50", ">= 50");
            let line = old
                .lines()
                .position(|line| line.contains("> 50"))
                .ok_or("the body holds no limit")?;
            let diff = format!(
                "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -{0} +{0} @@\n-{1}\n+{2}\n",
                line + 1,
                old.lines().nth(line).ok_or("no old line")?,
                new.lines().nth(line).ok_or("no new line")?,
            );
            for (input, expected, class) in [(50, 45, "exposed"), (12, 12, "weakly_exposed")] {
                // A `while` below its limit is a case of its own.
                if input == 12 && body.contains("while") {
                    continue;
                }
                let test = format!(
                    "from app import price\n\n\ndef test_price():\n    assert price({input}) == {expected}\n"
                );
                let finding = finding(&new, &test, &diff)?;
                assert_eq!(
                    finding["classification"], class,
                    "{new}price({input}): {finding}"
                );
            }
        }
    }
    Ok(())
}
