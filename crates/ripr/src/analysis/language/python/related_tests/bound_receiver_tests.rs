#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A local bound once to the owner's class is a receiver even when the test
//! constructs the class again elsewhere (#17495).
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::sink_alignment::parse_test_function_scope;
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

/// Locals bound to the owner's class by a test module with `prelude` between
/// the import and the test (#19072).
fn bound_locals_after(prelude: &str) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("src/ver.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Version.bump_pre")
        .ok_or("expected the bump_pre owner")?;
    let source = format!(
        "import src.ver as ver\nfrom src.ver import Version\n\n{prelude}\n\ndef test_bump():\n    v = Version(5)\n    assert v.bump_pre(\"\") == 1\n"
    );
    let tests = extract_tests(Path::new("tests/test_ver.py"), &source);
    let [test] = tests.as_slice() else {
        return Err("expected one test".into());
    };
    Ok(owner_method_bound_locals(
        test, owner, "Version", "bump_pre",
    ))
}

#[test]
fn an_unrebound_class_name_keeps_the_receiver_bound() -> Result<(), String> {
    // Controls: nothing rebinds `Version`; an unrelated class beside it does not.
    assert_eq!(bound_locals_after("")?, vec!["v".to_string()]);
    let sibling = "class Other:\n    def bump_pre(self, token):\n        return 1\n";
    assert_eq!(bound_locals_after(sibling)?, vec!["v".to_string()]);
    // A docstring that names the class is no write, also in a module that
    // writes some namespace (#21329).
    let docstring = "import sys\n\nsetattr(sys, \"flag\", 1)\n\n\ndef helper():\n    \"\"\"The Version is built here.\"\"\"  # noqa\n";
    assert_eq!(bound_locals_after(docstring)?, vec!["v".to_string()]);
    // An expected repr or an error message that names the class is no write
    // either (#22161).
    for mention in [
        "def check_repr():\n    assert repr(Version(1)) == \"Version(major=1, minor=0)\"\n",
        "def check_error():\n    with raises(TypeError, match=\"Version is frozen\"):\n        Version()\n",
    ] {
        let prelude = format!("import sys\n\nsetattr(sys, \"flag\", 1)\n\n\n{mention}");
        assert_eq!(
            bound_locals_after(&prelude)?,
            vec!["v".to_string()],
            "{mention}"
        );
    }
    Ok(())
}

#[test]
fn fixture_bodies_used_with_body_calls_parse_for_shadow_guard() -> Result<(), String> {
    for body in [
        "    v = Version(5)\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n",
        "    v = Version(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
        "    v = Legacy()\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n",
        "    v = Version(5)\n    v = Version(6)\n    assert v.bump_pre(\"\") == Version(6, \"1\")\n",
        "    v = Version(5)\n    def check(v):\n        return v.bump_pre(\"\")\n    assert check(Legacy()) == Version(5, \"1\")\n",
        "    v = Version(5)\n    def check(other):\n        return v.bump_pre(\"\")\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    ] {
        if parse_test_function_scope(body).is_none() {
            return Err(format!(
                "pattern-3 shadow guard must parse fixture bodies; unparsable snippet: {body:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_nested_function_parameter_shadowing_the_bound_local_is_not_a_receiver() -> Result<(), String> {
    let shadowed = "    v = Version(5)\n    def check(v):\n        return v.bump_pre(\"\")\n    assert check(Legacy()) == Version(5, \"1\")\n";
    assert!(bound_locals(shadowed)?.is_empty());
    assert!(!body_calls_method_on_owner_bound_receiver(
        shadowed, "Version", "bump_pre"
    ));
    let unshadowed = "    v = Version(5)\n    def check(other):\n        return v.bump_pre(\"\")\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n";
    assert_eq!(bound_locals(unshadowed)?, vec!["v".to_string()]);
    assert!(body_calls_method_on_owner_bound_receiver(
        unshadowed, "Version", "bump_pre"
    ));
    Ok(())
}

#[test]
fn a_rebound_class_name_binds_no_receiver() -> Result<(), String> {
    let rebindings = [
        "class Other:\n    pass\n\nVersion = Other\n",
        "class Version:\n    def bump_pre(self, token):\n        return 1\n",
        "Version = lambda *args: None\n",
        "def Version():\n    return None\n",
        "globals()[\"Version\"] = dict\n",
        "import sys\n\nsetattr(\n    sys.modules[__name__],\n    \"Version\",\n    dict,\n)\n",
        "exec(\n    \"Version = dict\"\n)\n",
        "from unittest.mock import patch\n\npatch(\"src.ver.Version\", dict).start()\n",
        "for name in \"Other Version\".split():\n    globals()[name] = dict\n",
        "ver.Version = dict\n",
        "from os.path import *\n",
        "class Other:\n    pass\n\n(Version := Other)\n",
        "class Other:\n    pass\n\nif (Version := Other):\n    pass\n",
        "class Other:\n    pass\n\n[(Version := Other) for _ in range(1)]\n",
    ];
    for prelude in rebindings {
        assert!(
            bound_locals_after(prelude)?.is_empty(),
            "a module that does `{prelude}` rebinds the class name"
        );
    }
    Ok(())
}
