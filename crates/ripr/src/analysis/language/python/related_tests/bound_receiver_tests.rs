#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A local bound once to the owner's class is a receiver even when the test
//! constructs the class again elsewhere (#17495).
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{body_calls_method_on_owner_bound_receiver, owner_method_bound_locals};
use std::path::Path;

const OWNER: &str = "class Version:\n    def __init__(self, patch, pre=None):\n        self.patch = patch\n        self.pre = pre\n\n    def bump_pre(self, token):\n        return Version(self.patch, \"1\")\n";

fn bound_locals(test_body: &str) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("src/ver.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Version.bump_pre")
        .ok_or("expected the bump_pre owner")?;
    let source = format!("from src.ver import Version\n\n\ndef test_bump():\n{test_body}");
    let tests = extract_tests(Path::new("tests/test_ver.py"), &source);
    let [test] = tests.as_slice() else {
        return Err("expected one test".into());
    };
    Ok(owner_method_bound_locals(
        test, owner, "Version", "bump_pre",
    ))
}

#[test]
fn a_second_construction_of_the_class_keeps_the_receiver_bound() -> Result<(), String> {
    let expected_local = "    v = Version(5)\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n";
    assert_eq!(bound_locals(expected_local)?, vec!["v".to_string()]);
    let inline_expected = "    v = Version(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n";
    assert_eq!(bound_locals(inline_expected)?, vec!["v".to_string()]);
    assert!(body_calls_method_on_owner_bound_receiver(
        expected_local,
        "Version",
        "bump_pre"
    ));
    Ok(())
}

#[test]
fn a_construction_bound_to_another_local_is_not_the_receiver() -> Result<(), String> {
    // `expected` holds the class but the method runs on `v`, a Legacy.
    let other_receiver = "    v = Legacy()\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n";
    assert!(bound_locals(other_receiver)?.is_empty());
    assert!(!body_calls_method_on_owner_bound_receiver(
        other_receiver,
        "Version",
        "bump_pre"
    ));
    // A receiver assigned twice stays unbound.
    let rebound = "    v = Version(5)\n    v = Version(6)\n    assert v.bump_pre(\"\") == Version(6, \"1\")\n";
    assert!(bound_locals(rebound)?.is_empty());
    assert!(!body_calls_method_on_owner_bound_receiver(
        rebound, "Version", "bump_pre"
    ));
    Ok(())
}
