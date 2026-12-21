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
const DOCSTRING_ENTRY: &str = "\"\"\"Defines the main() entry point.\"\"\"\n\n\
def main():\n    print(\"entry reached\")\n\n\n\
if __name__ == \"__main__\":\n    main()\n";
const DOCSTRING_DIFF: &str = include_str!("fixtures/runpy_docstring_paren.diff");
const DOCSTRING_IMPORT_ENTRY: &str = "\"\"\"Re-exports via import helpers.\"\"\"\n\n\
def main():\n    print(\"entry reached\")\n\n\n\
if __name__ == \"__main__\":\n    main()\n";
const DOCSTRING_IMPORT_DIFF: &str = include_str!("fixtures/runpy_docstring_import_word.diff");
const DOCSTRING_MULTILINE_ENTRY: &str = "\"\"\"Describes main() and import paths.\n\n\
Not executed at import.\"\"\"\n\n\
def main():\n    print(\"entry reached\")\n\n\n\
if __name__ == \"__main__\":\n    main()\n";
const DOCSTRING_MULTILINE_DIFF: &str = include_str!("fixtures/runpy_docstring_multiline.diff");
const HEADER_IMPORT_ENTRY: &str = "import os\n\n\
def main():\n    print(\"entry reached\")\n\n\n\
if __name__ == \"__main__\":\n    main()\n";
const HEADER_IMPORT_DIFF: &str = include_str!("fixtures/runpy_header_import.diff");
const HEADER_CALL_ENTRY: &str = "print(\"import (not a docstring)\")\n\n\
def main():\n    print(\"entry reached\")\n\n\n\
if __name__ == \"__main__\":\n    main()\n";
const HEADER_CALL_DIFF: &str = include_str!("fixtures/runpy_header_call.diff");
const OTHER_PROBE_ENTRY_DIFF: &str = include_str!("fixtures/runpy_other_probe_entry.diff");
const PROBE_INIT_DIFF: &str = include_str!("fixtures/runpy_probe_init.diff");
const PROBE_PACKAGE_RUNNER: &str = r#"import io
import runpy
import unittest
from contextlib import redirect_stdout


class ModuleEntry(unittest.TestCase):
    def test_executes(self):
        output = io.StringIO()
        with redirect_stdout(output):
            runpy.run_module("probe", run_name="__main__")
        self.assertEqual(output.getvalue(), "entry reached\n")

    def test_quiet(self):
        runpy.run_module("probe", run_name="probe")

    def test_import(self):
        import probe
"#;

struct Workspace<'a> {
    entry_path: &'a str,
    entry: &'a str,
    diff: &'a str,
    extra_files: &'a [(&'a str, &'a str)],
}

impl Workspace<'_> {
    fn flat() -> Self {
        Self {
            entry_path: "probe/entry.py",
            entry: ENTRY,
            diff: DIFF,
            extra_files: &[],
        }
    }
}

fn report(
    source: &str,
    shadow: Option<&str>,
    workspace: &Workspace<'_>,
) -> Result<Value, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let entry = root.join(workspace.entry_path);
    if let Some(parent) = entry.parent() {
        fs::create_dir_all(parent)?;
    }
    if workspace.entry_path.starts_with("probe/") {
        fs::create_dir_all(root.join("probe"))?;
        fs::write(root.join("probe/__init__.py"), "")?;
    }
    if workspace.entry_path.starts_with("src/probe/") {
        fs::create_dir_all(root.join("src/probe"))?;
        fs::write(root.join("src/probe/__init__.py"), "")?;
    }
    if workspace.entry_path.starts_with("other/probe/") {
        fs::create_dir_all(root.join("other/probe"))?;
        fs::write(root.join("other/probe/__init__.py"), "")?;
    }
    if workspace.entry_path == "probe/__init__.py" {
        fs::write(
            root.join("probe/entry.py"),
            "def main():\n    print(\"entry reached\")\n",
        )?;
    }
    fs::write(entry, workspace.entry)?;
    fs::write(root.join("test_entry.py"), source)?;
    fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    fs::write(root.join("entry.diff"), workspace.diff)?;
    for (path, contents) in workspace.extra_files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, contents)?;
    }
    if let Some(path) = shadow {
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
    Ok(report)
}

fn check_linked(
    source: &str,
    shadow: Option<&str>,
    workspace: &Workspace<'_>,
    lines: [u64; 2],
    linked: bool,
) -> Result<(), Box<dyn Error>> {
    let report = report(source, shadow, workspace)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    for line in lines {
        let finding = findings
            .iter()
            .find(|finding| finding["probe"]["line"] == line)
            .ok_or_else(|| format!("missing finding on line {line}: {report}"))?;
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

fn check(source: &str, extra: Option<&str>, linked: bool) -> Result<(), Box<dyn Error>> {
    check_linked(source, extra, &Workspace::flat(), [5, 6], linked)
}

#[test]
fn literal_module_as_main_reaches_both_entry_lines() -> Result<(), Box<dyn Error>> {
    check(TEST, None, true)
}

#[test]
fn module_docstring_with_parenthesis_or_import_still_relates() -> Result<(), Box<dyn Error>> {
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "probe/entry.py",
            entry: DOCSTRING_ENTRY,
            diff: DOCSTRING_DIFF,
            extra_files: &[],
        },
        [7, 8],
        true,
    )?;
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "probe/entry.py",
            entry: DOCSTRING_IMPORT_ENTRY,
            diff: DOCSTRING_IMPORT_DIFF,
            extra_files: &[],
        },
        [7, 8],
        true,
    )?;
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "probe/entry.py",
            entry: DOCSTRING_MULTILINE_ENTRY,
            diff: DOCSTRING_MULTILINE_DIFF,
            extra_files: &[],
        },
        [9, 10],
        true,
    )
}

#[test]
fn src_layout_pythonpath_resolves_literal_module() -> Result<(), Box<dyn Error>> {
    let entry = ENTRY;
    let diff = "--- a/src/probe/entry.py\n+++ b/src/probe/entry.py\n@@ -1,2 +1,6 @@\n def main():\n     print(\"entry reached\")\n+\n+\n+if __name__ == \"__main__\":\n+    main()\n";
    let pyproject = "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n";
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "src/probe/entry.py",
            entry,
            diff,
            extra_files: &[("pyproject.toml", pyproject)],
        },
        [5, 6],
        true,
    )
}

#[test]
fn non_admitted_module_root_stays_unrelated() -> Result<(), Box<dyn Error>> {
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "other/probe/entry.py",
            entry: ENTRY,
            diff: OTHER_PROBE_ENTRY_DIFF,
            extra_files: &[],
        },
        [5, 6],
        false,
    )
}

#[test]
fn package_init_is_not_a_run_module_probe_target() -> Result<(), Box<dyn Error>> {
    check_linked(
        PROBE_PACKAGE_RUNNER,
        None,
        &Workspace {
            entry_path: "probe/__init__.py",
            entry: ENTRY,
            diff: PROBE_INIT_DIFF,
            extra_files: &[],
        },
        [5, 6],
        false,
    )
}

#[test]
fn header_code_before_entry_guard_stays_unrelated() -> Result<(), Box<dyn Error>> {
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "probe/entry.py",
            entry: HEADER_IMPORT_ENTRY,
            diff: HEADER_IMPORT_DIFF,
            extra_files: &[],
        },
        [7, 8],
        false,
    )?;
    check_linked(
        TEST,
        None,
        &Workspace {
            entry_path: "probe/entry.py",
            entry: HEADER_CALL_ENTRY,
            diff: HEADER_CALL_DIFF,
            extra_files: &[],
        },
        [7, 8],
        false,
    )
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

#[test]
fn direct_first_statement_requires_main_mode() -> Result<(), Box<dyn Error>> {
    let test = "import runpy\n\ndef test_executes():\n    runpy.run_module('probe.entry', run_name='__main__')\n";
    check(test, None, true)?;
    check(&test.replace("'__main__'", "'probe.entry'"), None, false)
}

#[test]
fn ordinary_candidate_survives_a_runner_in_the_same_test() -> Result<(), Box<dyn Error>> {
    let entry = ENTRY.replace("print(\"entry reached\")", "return 7");
    let diff = DIFF.replace(
        "     print(\"entry reached\")",
        "-    return 6\n+    return 7",
    );
    let both = "from probe.entry import main\nimport runpy\n\ndef test_executes():\n    runpy.run_module('probe.entry', run_name='__main__')\n    assert main() == 7\n";
    for (source, has_call) in [
        (both.to_string(), true),
        (both.replace("'__main__'", "'probe.entry'"), true),
        (both.replace("main() == 7", "1 == 1"), false),
    ] {
        let result = report(
            &source,
            None,
            &Workspace {
                entry_path: "probe/entry.py",
                entry: &entry,
                diff: &diff,
                extra_files: &[],
            },
        )?;
        let findings = result["findings"].as_array().ok_or("missing findings")?;
        assert_eq!(findings.len(), 3);
        for line in [2, 5, 6] {
            let f = findings
                .iter()
                .find(|f| f["probe"]["line"] == line)
                .ok_or("missing line")?;
            let rows = f["related_tests"].as_array().ok_or("missing test rows")?;
            if line == 2 && !has_call {
                assert!(rows.is_empty());
                assert_eq!(f["classification"], "no_static_path");
                continue;
            }
            assert_eq!(rows.len(), 1, "{f}");
            let row = &rows[0];
            assert_eq!(row["name"], "test_executes");
            assert_eq!(row["file"], "test_entry.py");
            assert_eq!(row["line"], 4);
            let relation = if line == 2 {
                assert_eq!(row["oracle"], "assert main() == 7");
                assert_eq!(row["oracle_kind"], "exact_value");
                assert_eq!(row["oracle_strength"], "strong");
                "syntactic_call"
            } else {
                assert_eq!(row["oracle"], "");
                assert_eq!(row["oracle_strength"], "unknown");
                assert_eq!(row["oracle_kind"], "unknown");
                assert_eq!(f["ripr"]["reach"]["state"], "weak");
                assert_eq!(f["ripr"]["reach"]["confidence"], "low");
                if has_call {
                    "same_stem"
                } else {
                    "run_module_as_main"
                }
            };
            let evidence = f["evidence"].as_array().ok_or("missing evidence")?;
            let relations: Vec<_> = evidence
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| s.starts_with("related_test_relation: "))
                .collect();
            assert_eq!(
                relations,
                [format!("related_test_relation: {relation} (test_executes)")]
            );
        }
    }
    Ok(())
}
