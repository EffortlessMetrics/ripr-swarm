#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #9098: a patch of a name the owner cannot reach is not a mocked
//! module; every ambiguous shape keeps the limit.

use super::*;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use std::path::Path;

const OWNER_SOURCE: &str = "def rate_for(region):\n    return 1\n\n\ndef tax_for(amount, region):\n    base = amount * 2\n    return base * rate_for(region)\n";

fn exempt(test_source: &str) -> bool {
    let owners = extract_owners(Path::new("src/subject.py"), OWNER_SOURCE);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "tax_for")
        .expect("owner extracts");
    let tests = extract_tests(Path::new("tests/test_subject.py"), test_source);
    let test = tests.first().expect("test extracts");
    unrelated_literal_patch(test, owner, OWNER_SOURCE)
}

fn with_patch(statement: &str) -> String {
    format!(
        "from unittest.mock import patch\n\n\ndef test_tax():\n    {statement}\n    assert tax_for(10, \"x\") == 30\n"
    )
}

#[test]
fn a_literal_patch_of_an_unrelated_name_is_exempt() {
    for statement in [
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass",
        "with patch(\"os.getcwd\"):\n        pass",
        "patch(\"os.getcwd\", return_value=\"/tmp\").start()",
        "mock.patch(\"os.getcwd\", return_value=\"/tmp\")",
        "monkeypatch.setattr(\"os.getcwd\", lambda: \"/tmp\")",
        "monkeypatch.setattr(os, \"getcwd\", lambda: \"/tmp\")",
        "with patch.object(os, \"getcwd\", return_value=\"/tmp\"):\n        pass",
    ] {
        assert!(exempt(&with_patch(statement)), "{statement}");
    }
}

#[test]
fn a_patch_that_can_reach_the_owner_stays_limited() {
    for statement in [
        // The owner itself, its module, its callee and a name its file
        // mentions are all reachable from a patch.
        "with patch(\"src.subject.tax_for\", return_value=1):\n        pass",
        "with patch(\"src.subject.rate_for\", return_value=1):\n        pass",
        "with patch(\"subject.tax_for\", return_value=1):\n        pass",
        "monkeypatch.setattr(\"src.subject.tax_for\", lambda a, r: 1)",
        // Non-literal, concatenated and prefixed targets are unread.
        "with patch(target, return_value=1):\n        pass",
        "with patch(\"os.\" + \"getcwd\", return_value=\"/tmp\"):\n        pass",
        "with patch(f\"os.getcwd\", return_value=\"/tmp\"):\n        pass",
        // Ambiguous mock forms keep the limit whatever they name.
        "with patch.dict(\"os.environ\", {\"A\": \"1\"}):\n        pass",
        "with patch.multiple(\"os\", getcwd=lambda: \"/tmp\"):\n        pass",
        "monkeypatch.setitem(os.environ, \"A\", \"1\")",
        "monkeypatch.delattr(os, \"getcwd\")",
        // One related patch among unrelated ones still limits the test.
        "with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass\n    with patch(\"src.subject.rate_for\", return_value=1):\n        pass",
    ] {
        assert!(!exempt(&with_patch(statement)), "{statement}");
    }
}

#[test]
fn an_unread_owner_and_a_patch_decorator_stay_limited() {
    let owners = extract_owners(Path::new("src/subject.py"), OWNER_SOURCE);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "tax_for")
        .expect("owner extracts");
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        &with_patch("with patch(\"os.getcwd\", return_value=\"/tmp\"):\n        pass"),
    );
    let test = tests.first().expect("test extracts");
    assert!(!unrelated_literal_patch(test, owner, ""));
}
