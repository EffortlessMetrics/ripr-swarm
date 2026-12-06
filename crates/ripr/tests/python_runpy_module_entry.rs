//! The literal stdlib runner relates only its target's entry statements.
#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const TEST: &str = r#"import io
import runpy
import unittest
from contextlib import redirect_stdout


class ModuleEntry(unittest.TestCase):
    def test_executes(self):
        output = io.StringIO()
        with redirect_stdout(output):
            runpy.run_module("probe.entry", run_name="__main__")
        self.assertEqual(output.getvalue(), "entry reached\n")

    def test_quiet(self):
        runpy.run_module("probe.entry", run_name="probe.entry")

    def test_import(self):
        import probe.entry
"#;
const ENTRY: &str =
    "def main():\n    print(\"entry reached\")\n\n\nif __name__ == \"__main__\":\n    main()\n";
const DIFF: &str = "--- a/probe/entry.py\n+++ b/probe/entry.py\n@@ -1,2 +1,6 @@\n def main():\n     print(\"entry reached\")\n+\n+\n+if __name__ == \"__main__\":\n+    main()\n";

fn check(source: &str, extra: Option<&str>, linked: bool) -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("probe"))?;
    fs::write(root.join("probe/__init__.py"), "")?;
    fs::write(root.join("probe/entry.py"), ENTRY)?;
    fs::write(root.join("test_entry.py"), source)?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    fs::write(root.join("entry.diff"), DIFF)?;
    if let Some(path) = extra {
        let path = root.join(path);
        fs::create_dir_all(path.parent().ok_or("extra file needs a parent")?)?;
        fs::write(path, "")?;
    }
    let result = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "entry.diff",
            "--format",
            "json",
        ])
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&result.stdout)?;
    assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
    assert_eq!(
        report["analysis_outcome"]["outcome"]["limitations"],
        serde_json::json!([])
    );
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 2, "{report}");
    for (finding, line) in findings.iter().zip([5, 6]) {
        assert_eq!(finding["probe"]["line"], line, "{finding}");
        let rows = finding["related_tests"]
            .as_array()
            .ok_or("missing test rows")?;
        if linked {
            assert_eq!(rows.len(), 1, "{finding}");
            assert_eq!(rows[0]["name"], "test_executes");
            assert_eq!(rows[0]["file"], "test_entry.py");
            assert!(
                finding["evidence"]
                    .to_string()
                    .contains("related_test_relation: run_module_as_main")
            );
            assert_eq!(rows[0]["oracle_kind"], "unknown");
            assert_eq!(rows[0]["oracle"], "", "{}", rows[0]);
            assert_eq!(finding["classification"], "weakly_exposed");
            assert_eq!(finding["ripr"]["reach"]["state"], "weak");
            assert_eq!(finding["ripr"]["reach"]["confidence"], "low");
            assert_eq!(rows[0]["oracle_strength"], "unknown");
        } else {
            assert!(rows.is_empty(), "{finding}");
            assert_eq!(finding["classification"], "no_static_path");
        }
    }
    Ok(())
}

#[test]
fn literal_module_as_main_reaches_both_entry_lines() -> Result<(), Box<dyn Error>> {
    check(TEST, None, true)
}

#[test]
fn unresolved_runner_or_target_keeps_both_gaps() -> Result<(), Box<dyn Error>> {
    for (old, new) in [
        (
            "\"probe.entry\", run_name=\"__main__\"",
            "\"other.entry\", run_name=\"__main__\"",
        ),
        (
            "\"probe.entry\", run_name=\"__main__\"",
            "module, run_name=\"__main__\"",
        ),
        ("run_name=\"__main__\"", "run_name=name"),
        ("import runpy\n", "import surrogate as runpy\n"),
        ("import runpy\n", "from . import runpy\n"),
        (
            "self.assertEqual(output.getvalue(),",
            "yield (output.getvalue(),",
        ),
        ("with redirect_stdout(output):", "if False:"),
        (
            "with redirect_stdout(output):",
            "with fake_redirect(output):",
        ),
        ("run_name=\"__main__\"", "run_name=\"probe.entry\""),
        (
            "output = io.StringIO()",
            "runpy = surrogate\n        output = io.StringIO()",
        ),
        (
            "output = io.StringIO()",
            "runpy.run_module = surrogate\n        output = io.StringIO()",
        ),
    ] {
        check(&TEST.replace(old, new), None, false)?;
    }
    check(TEST, Some("runpy.py"), false)?;
    check(TEST, Some("runpy/__init__.py"), false)?;
    check(TEST, Some("probe/entry/__init__.py"), false)
}
