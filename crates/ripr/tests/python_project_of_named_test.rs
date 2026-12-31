//! The note that command-line tests may exercise an uncovered Python function
//! names a test of the changed file's own project, not one of another project
//! in the same repository (#23116).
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

const LIB: &str = "def limit(value):\n    if value >= 10:\n        return 2\n    return 1\n";
const CLI_TEST: &str = "from click.testing import CliRunner\n\nimport core\nfrom aws.cli import app\n\n\ndef test_deploy():\n    runner = CliRunner()\n    result = runner.invoke(app, [\"deploy\"])\n    assert result.exit_code == 0\n";
const PROJECT: &str = "[project]\nname = \"core\"\nversion = \"1.0\"\n";

/// The first missing line for the uncovered `limit` in `owner`, with the
/// command-line test at `test` and project files in `projects`.
fn missing(label: &str, owner: &str, test: &str, projects: &[&str]) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-py-runner-note-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['python']\n")?;
    write_file(root, owner, LIB)?;
    let package = Path::new(owner).with_file_name("__init__.py");
    write_file(root, &package.to_string_lossy(), "")?;
    write_file(root, test, CLI_TEST)?;
    for project in projects {
        write_file(root, project, PROJECT)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{owner} b/{owner}\n--- a/{owner}\n+++ b/{owner}\n@@ -1,4 +1,4 @@\n def limit(value):\n-    if value > 10:\n+    if value >= 10:\n         return 2\n     return 1\n"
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
    assert_eq!(finding["classification"], "no_static_path", "{label}");
    finding["missing"][0]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("{label}: no missing line in {report}"))
}

#[test]
fn a_command_line_test_of_another_project_is_not_named() -> Result<(), String> {
    let (aws_test, aws_project) = (
        "integrations/aws/tests/test_cli.py",
        "integrations/aws/pyproject.toml",
    );
    let text = missing(
        "other-project",
        "src/core/lib.py",
        aws_test,
        &["pyproject.toml", aws_project],
    )?;
    assert!(text.starts_with("ripr found no Python test"), "{text}");
    Ok(())
}

#[test]
fn a_command_line_test_that_covers_the_project_is_named() -> Result<(), String> {
    for (label, owner, test, projects) in [
        (
            "one-project",
            "src/core/lib.py",
            "tests/test_cli.py",
            &["pyproject.toml"][..],
        ),
        (
            "same-nested-project",
            "libs/core/src/core/lib.py",
            "libs/core/tests/test_cli.py",
            &["libs/core/pyproject.toml"],
        ),
        (
            "tests-at-the-root",
            "libs/core/src/core/lib.py",
            "tests/test_cli.py",
            &["pyproject.toml", "libs/core/pyproject.toml"],
        ),
    ] {
        let text = missing(label, owner, test, projects)?;
        assert!(text.contains(&format!("`{test}:7`")), "{label}: {text}");
    }
    Ok(())
}
