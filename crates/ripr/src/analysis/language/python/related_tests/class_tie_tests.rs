//! A changed method is answered with a test file that imports its class, not
//! with tests of another class that has a method of the same name (#22984).

use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::analysis::language::python::{PythonTest, classify};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const OWNER: &str = "class Tool:\n    def __init__(self):\n        self.done = []\n\n    def process(self, event):\n        if event != \"error\":\n            self.done.append(event)\n        return True\n";

/// Another class's test: it calls a `process` of its own class.
const OTHER: (&str, &str) = (
    "libs/a/tests/test_values.py",
    "from core.values import Values\n\n\ndef test_values():\n    t = Values()\n    assert t.process(\"x\") is True\n",
);

/// Tests of the class that reach `process` through another object.
const OWN: (&str, &str) = (
    "libs/b/tests/test_tool.py",
    "from tools.tool import Tool\nfrom core.mux import Mux\n\n\ndef test_push():\n    tool = Tool()\n    mux = Mux([tool])\n    mux.push(\"error\")\n    assert tool.done == []\n",
);

fn finding(files: &[(&str, &str)]) -> Result<Finding, String> {
    let owner_file = Path::new("libs/b/src/tools/tool.py");
    let owners = extract_owners(owner_file, OWNER);
    let tests: Vec<PythonTest> = files
        .iter()
        .flat_map(|(path, source)| extract_tests(Path::new(path), source))
        .collect();
    classify::classify_change_with_context(
        owner_file,
        6,
        "        if event != \"error\":",
        Some("        if event == \"error\":"),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .ok_or_else(|| "the changed line should classify".to_string())
}

#[test]
fn the_test_file_that_imports_the_class_is_named() -> Result<(), String> {
    let finding = finding(&[OTHER, OWN])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.related_tests.len(), 1);
    assert_eq!(
        finding.missing.first().map(String::as_str),
        Some(
            "The related tests call a method named `process`, but none of their files imports `Tool`, so they may run another class. `libs/b/tests/test_tool.py` imports `Tool`, but ripr cannot tell whether it would notice this change. Break the changed line and run the tests in `libs/b/tests/test_tool.py`; if they still pass, add an assertion there that fails when the line is wrong."
        )
    );
    Ok(())
}

/// A parametrized value and pytest's own fixtures do not build the class.
#[test]
fn a_parametrized_value_is_no_fixture() -> Result<(), String> {
    let other = "import pytest\nfrom core.values import Values\n\n\n@pytest.mark.parametrize(\"event\", [\"x\", \"y\"])\ndef test_values(event, tmp_path):\n    t = Values(tmp_path)\n    assert t.process(event) is True\n";
    let finding = finding(&[("libs/a/tests/test_values.py", other), OWN])?;
    let missing = finding.missing.first().cloned().unwrap_or_default();
    assert!(
        missing.contains("run the tests in `libs/b/tests/test_tool.py`"),
        "{missing}"
    );
    Ok(())
}

#[test]
fn a_related_test_that_may_hold_the_class_keeps_its_place() -> Result<(), String> {
    for (path, source) in [
        // Its file imports the class; the object comes from a helper.
        (
            "libs/a/tests/test_made.py",
            "from tools.tool import Tool\nfrom core.make import make\n\n\ndef test_made():\n    t = make()\n    assert t.process(\"x\") is True\n",
        ),
        // The fixture is not read, so it may build the class.
        (
            "libs/a/tests/test_made.py",
            "def test_made(tool):\n    assert tool.process(\"x\") is True\n",
        ),
    ] {
        let finding = finding(&[(path, source), OWN])?;
        let missing = finding.missing.first().cloned().unwrap_or_default();
        assert!(!missing.contains("may run another class"), "{missing}");
    }
    Ok(())
}

#[test]
fn a_class_no_test_file_imports_is_said_to_be_so() -> Result<(), String> {
    let finding = finding(&[OTHER])?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        finding.missing.first().map(String::as_str),
        Some(
            "`test_values` (libs/a/tests/test_values.py:4) calls a method named `process`, but ripr found no test file that imports `Tool`, so it may run another class, and ripr cannot tell whether it would notice this change. Break the changed line and run the tests; if none fails, add a test that calls `process` on a `Tool`."
        )
    );
    Ok(())
}

#[test]
fn a_test_whose_file_imports_the_class_is_listed_first() -> Result<(), String> {
    let finding = finding(&[
        OTHER,
        (
            "libs/b/tests/test_tool.py",
            "from tools.tool import Tool\nfrom core.make import make\n\n\ndef test_made():\n    t = make(Tool)\n    assert t.process(\"x\") is True\n",
        ),
    ])?;
    let names: Vec<&str> = finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    assert_eq!(names, ["test_made", "test_values"]);
    let missing = finding.missing.first().cloned().unwrap_or_default();
    assert!(missing.contains("run `test_made`"), "{missing}");
    Ok(())
}
