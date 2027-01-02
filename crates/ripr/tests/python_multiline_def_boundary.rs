//! #15292: a Python owner whose `def` spans several lines (`max_age: int | None
//! = None,` on a continuation line) is not "rebinding" its parameter. The
//! continuation lines used to read as annotated assignments in the owner body,
//! which made the compared parameter look rebound, left the boundary
//! activation unknown, and kept the oracle verdict: a `>` to `>=` flip that no
//! test places on the boundary read `exposed`. The control places the boundary
//! and stays `exposed`.
//!
//! A test can also read a header annotation without calling the function
//! (#21928). Preserve that line and only the test reading the edited key.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const OWNER_OLD: &str = "def expired(\n    now: int,\n    max_age: int | None = None,\n    strict: bool = False,\n) -> int:\n    age = now - 100\n    if age > max_age:\n        return 1\n    return 0\n";
const OFF_BOUNDARY_TEST: &str = "from fx.core import expired\n\n\ndef test_expired():\n    assert expired(105, max_age=10) == 0\n    assert expired(111, max_age=10) == 1\n";

/// A boundary test needs the compared operand to be a parameter: the control
/// compares two parameters, one of which the test places on the other.
const CONTROL_OLD: &str = "def over(\n    age: int,\n    max_age: int | None = None,\n) -> int:\n    if age > max_age:\n        return 1\n    return 0\n";
const CONTROL_TEST: &str = "from fx.core import over\n\n\ndef test_over():\n    assert over(10, max_age=10) == 0\n    assert over(11, max_age=10) == 1\n";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    fn create(old: &str, test: &str) -> Result<Self, String> {
        Self::edit(old, &old.replace("> max_age", ">= max_age"), test)
    }

    fn edit(old: &str, new: &str, test: &str) -> Result<Self, String> {
        Self::with_helper(old, new, test, None)
    }

    fn with_helper(old: &str, new: &str, test: &str, helper: Option<&str>) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-multiline-def-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self(root);
        repo.write(".gitignore", "__pycache__/\ntarget/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        repo.write(
            "pyproject.toml",
            "[project]\nname = \"fx\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        )?;
        repo.write("src/fx/__init__.py", "")?;
        repo.write("src/fx/core.py", old)?;
        if let Some(helper) = helper {
            repo.write("src/fx/other.py", helper)?;
        }
        repo.write("tests/test_t.py", test)?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write("src/fx/core.py", new)?;
        fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())
    }

    fn report(&self) -> Result<serde_json::Value, String> {
        let output: Output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--base", "HEAD~1", "--format", "json"])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
    }

    fn classification(&self) -> Result<String, String> {
        let value = self.report()?;
        let findings = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "check json must carry findings".to_string())?;
        let [finding] = findings.as_slice() else {
            return Err(format!("exactly one finding expected: {findings:?}"));
        };
        finding
            .get("classification")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("finding must carry a classification: {finding}"))
    }
}

const WRAPPED: &str = "def f(\n    x: int,\n) -> int:\n    return x + 1\n";
const JOINED: &str = "def f(x: float) -> int:\n    return x + 1\n";

#[test]
fn an_annotation_reader_keeps_only_the_line_and_test_for_its_key() -> Result<(), String> {
    for (old, new, imports, body, line) in [
        (
            WRAPPED,
            JOINED,
            "from typing import get_type_hints as hints\nimport fx.core as m",
            "assert hints(m.f)['x'] is int",
            1,
        ),
        (
            JOINED,
            WRAPPED,
            "import typing as t\nfrom fx.core import f as read",
            "assert t.get_type_hints(read)['x'] is float",
            2,
        ),
        (
            JOINED,
            "def f(\n    x: float,\n) -> str:\n    return x + 1\n",
            "from fx.core import f as read",
            "assert read.__annotations__['return'] is int, 'unexpected yield'",
            3,
        ),
        (
            WRAPPED,
            JOINED,
            "from typing import get_type_hints as hints\nimport fx.core as m",
            "details = hints(m.f)\n    assert details['x'] is int",
            1,
        ),
        (
            JOINED,
            WRAPPED,
            "import typing as t\nfrom fx.core import f as read",
            "types = t.get_type_hints(read)\n    assert float == types['x']",
            2,
        ),
        (
            JOINED,
            "def f(\n    x: float,\n) -> str:\n    return x + 1\n",
            "from fx.core import f as read",
            "annotations = read.__annotations__\n    assert int is annotations['return']",
            3,
        ),
    ] {
        let test = format!(
            "{imports}\nfrom fx.core import f\n\ndef test_read():\n    {body}\n\ndef test_call():\n    assert f(3) == 4\n"
        );
        let report = Repo::edit(old, new, &test)?.report()?;
        assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
        let findings = report["findings"].as_array().ok_or("missing findings")?;
        let [finding] = findings.as_slice() else {
            return Err(format!("expected one finding for {body}, got {findings:?}"));
        };
        let probe = &finding["probe"];
        assert_eq!(probe["file"], "src/fx/core.py");
        assert_eq!(probe["owner"], "python:src/fx/core.py::f");
        assert_eq!(probe["family"], "static_unknown");
        assert_eq!(probe["line"], line);
        assert_eq!(
            probe["expression"],
            new.lines().nth(line - 1).ok_or("missing line")?
        );
        assert_eq!(finding["source_currentness"], "candidate_current");
        assert_eq!(finding["classification"], "static_unknown");
        let rows = finding["related_tests"].as_array().ok_or("missing tests")?;
        let [row] = rows.as_slice() else {
            return Err(format!(
                "only the metadata reader should be related, got {rows:?}"
            ));
        };
        assert_eq!(row["name"], "test_read");
        assert_eq!(row["file"], "tests/test_t.py");
        assert_eq!(row["line"], imports.lines().count() + 3);
        assert_eq!(row["oracle_strength"], "unknown");
        assert_eq!(row["oracle_kind"], "unknown");
        assert_eq!(row["oracle"], "");
        assert!(finding["evidence"].as_array().is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry == "related_test_relation: annotation_read (test_read)")
        }));
    }
    Ok(())
}

#[test]
fn the_assertion_must_index_the_same_local_annotation_mapping() -> Result<(), String> {
    let test = r"import fx.core as m
from typing import get_type_hints as hints

class Snapshot(dict):
    expected = int
cached = Snapshot(x=int)

def test_read():
    details = hints(m.f)
    assert details['x'] is int

def test_other_key():
    details = hints(m.f)
    assert details['return'] is int

def test_other_mapping():
    details = hints(m.f)
    assert cached['x'] is int

def test_overwritten():
    details = hints(m.f)
    details = cached
    assert details['x'] is int

def test_rebound_in_comparison():
    details = hints(m.f)
    assert (details := cached).expected is details['x']

def test_message():
    details = hints(m.f)
    assert m.f(3) == 4, details['x']
";
    let report = Repo::edit(WRAPPED, JOINED, test)?.report()?;
    assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!(
            "expected the parameter annotation, got {findings:?}"
        ));
    };
    assert_eq!(finding["related_tests_total"], 1, "{finding}");
    assert_eq!(finding["related_tests"][0]["name"], "test_read");
    Ok(())
}

#[test]
fn a_read_annotation_keeps_the_adjacent_body_deletions() -> Result<(), String> {
    let old = WRAPPED.replace("    return", "    if x < 0:\n        return 0\n    return");
    let test = "from fx.core import f\n\ndef test_read():\n    assert f.__annotations__['x'] is int\n\ndef test_call():\n    assert f(3) == 4\n";
    let report = Repo::edit(&old, JOINED, test)?.report()?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 3, "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|row| row["source_currentness"] == "candidate_current"
                && row["probe"]["line"] == 1
                && row["classification"] == "static_unknown")
    );
    for line in [4, 5] {
        assert!(
            findings
                .iter()
                .any(|row| row["source_currentness"] == "base_deleted" && row["base_line"] == line)
        );
    }
    Ok(())
}

#[test]
fn layout_other_keys_and_shadowed_readers_keep_the_quiet_header() -> Result<(), String> {
    let layout = JOINED.replace("float", "int");
    for (new, body) in [
        (layout.as_str(), "assert hints(m.f)['x'] is int"),
        (JOINED, "assert hints(m.f)['return'] is int"),
        (JOINED, "assert m.f(3) == 4  # hints(m.f)['x']"),
        (JOINED, "assert m.f(3) == 4, hints(m.f)['x']"),
        (JOINED, "assert hints(m.f)['x'] is int\n    yield 1"),
        (
            JOINED,
            "def hints(f):\n        return {'x': int}\n    assert hints(m.f)['x'] is int",
        ),
    ] {
        let test = format!(
            "import fx.core as m\nfrom typing import get_type_hints as hints\n\ndef test_read():\n    {body}\n"
        );
        let report = Repo::edit(WRAPPED, new, &test)?.report()?;
        assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
        assert_eq!(report["findings"], serde_json::json!([]), "{body}");
    }
    Ok(())
}

#[test]
fn replaced_imports_and_annotations_do_not_link_a_reader() -> Result<(), String> {
    let test = "import fx.core as m\nimport fx.other\n\ndef test_read():\n    assert m.f.__annotations__['x'] is int\n";
    for (source, helper) in [
        (
            "from fx.core import f\ndef other(x: int): pass\nalias = (f := other)\n\ndef test_read():\n    assert f.__annotations__['x'] is int\n",
            None,
        ),
        (
            test,
            Some("import fx.core as m\ndef other(x: int): pass\nm.f = other\n"),
        ),
        (
            test,
            Some("import fx.core as m\nm.f.__annotations__['x'] = int\n"),
        ),
    ] {
        let report = Repo::with_helper(WRAPPED, JOINED, source, helper)?.report()?;
        assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
        assert_eq!(
            report["findings"],
            serde_json::json!([]),
            "{source} {helper:?}"
        );
    }
    Ok(())
}

#[test]
fn replacing_get_type_hints_leaves_only_the_direct_mapping_reader() -> Result<(), String> {
    let helper = "import typing\nreal = typing.get_type_hints\ndef fake(target):\n    return {'x': int}\ntyping.get_type_hints = fake\ndef restore():\n    typing.get_type_hints = real\n";
    let test = "import fx.core as m\nimport fx.other\nfrom typing import get_type_hints as hints\nfx.other.restore()\n\ndef test_fake():\n    assert hints(m.f)['x'] is int\n\ndef test_local_fake():\n    details = hints(m.f)\n    assert details['x'] is int\n\ndef test_mapping():\n    assert m.f.__annotations__['x'] is int\n";
    let report = Repo::with_helper(WRAPPED, JOINED, test, Some(helper))?.report()?;
    assert_eq!(report["analysis_outcome"]["analysis_complete"], true);
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected only the mapping read, got {findings:?}"));
    };
    assert_eq!(finding["classification"], "static_unknown");
    let rows = finding["related_tests"].as_array().ok_or("missing tests")?;
    let [reader] = rows.as_slice() else {
        return Err(format!("unexpected related tests {rows:?}"));
    };
    assert_eq!(reader["name"], "test_mapping");
    assert_eq!(reader["oracle_strength"], "unknown");
    Ok(())
}

#[test]
fn multiline_def_boundary_no_test_places_reads_weak() -> Result<(), String> {
    let repo = Repo::create(OWNER_OLD, OFF_BOUNDARY_TEST)?;
    let class = repo.classification()?;
    if class != "weakly_exposed" {
        return Err(format!(
            "no test places age == max_age, so the flip must not read exposed; got {class}"
        ));
    }
    Ok(())
}

#[test]
fn multiline_def_boundary_a_test_places_stays_exposed() -> Result<(), String> {
    let repo = Repo::create(CONTROL_OLD, CONTROL_TEST)?;
    let class = repo.classification()?;
    if class != "exposed" {
        return Err(format!(
            "over(10, max_age=10) places the boundary, so the flip stays exposed; got {class}"
        ));
    }
    Ok(())
}
