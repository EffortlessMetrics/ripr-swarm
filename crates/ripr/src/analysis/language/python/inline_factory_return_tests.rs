#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Inline `factory(...)(...)` reach for returned nested functions (#21866).

use super::PythonOwner;
use super::classify::classify_change;
use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::{PythonRelationKind, apply_class_facts, related_test_relation};
use crate::domain::ExposureClass;
use std::path::Path;

const OPTIONAL_SOURCE: &str = "def optional(f):\n    def conv(v):\n        if v is None or v == \"\":\n            return None\n        return f(v)\n\n    return conv\n";

fn conv_owner(owners: &[PythonOwner]) -> Result<&PythonOwner, String> {
    owners
        .iter()
        .find(|owner| owner.qualified_name == "optional.conv")
        .ok_or_else(|| "optional.conv owner missing".to_string())
}

#[test]
fn inline_factory_call_links_like_a_bound_local() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("m.py"), OPTIONAL_SOURCE);
    apply_class_facts(&mut owners);
    let inline = extract_tests(
        Path::new("test_m.py"),
        "from m import optional\n\n\ndef test_conv():\n    assert optional(int)(\"\") is None\n",
    );
    let owner = conv_owner(&owners)?;
    assert_eq!(
        related_test_relation(&inline[0], owner),
        Some(PythonRelationKind::InlineFactoryReturn)
    );
    let bound = extract_tests(
        Path::new("test_m.py"),
        "from m import optional\n\n\ndef test_conv():\n    conv = optional(int)\n    assert conv(\"\") is None\n",
    );
    assert_eq!(
        related_test_relation(&bound[0], owner),
        Some(PythonRelationKind::SyntacticCall)
    );
    let Some(finding) = classify_change(
        Path::new("m.py"),
        3,
        "        if v is None or v == \"\":",
        &owners,
        &inline,
    ) else {
        return Err("expected a finding on conv".to_string());
    };
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        !finding.related_tests.is_empty(),
        "inline factory call must relate the test"
    );
    Ok(())
}

#[test]
fn attribute_qualified_factory_call_links() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("pkg/m.py"), OPTIONAL_SOURCE);
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("test_m.py"),
        "import pkg.m as m\n\n\ndef test_conv():\n    assert m.optional(int)(\"\") is None\n",
    );
    let owner = conv_owner(&owners)?;
    assert_eq!(
        related_test_relation(&tests[0], owner),
        Some(PythonRelationKind::InlineFactoryReturn)
    );
    Ok(())
}

#[test]
fn factory_call_without_chained_invoke_does_not_link() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("m.py"), OPTIONAL_SOURCE);
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("test_m.py"),
        "from m import optional\n\n\ndef test_conv():\n    assert optional(int) is not None\n",
    );
    let owner = conv_owner(&owners)?;
    assert_eq!(related_test_relation(&tests[0], owner), None);
    Ok(())
}

#[test]
fn imported_factory_alias_uses_local_spelling() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("m.py"), OPTIONAL_SOURCE);
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("test_m.py"),
        "from m import optional as opt\n\n\ndef test_conv():\n    assert opt(int)(\"\") is None\n",
    );
    let owner = conv_owner(&owners)?;
    assert_eq!(
        related_test_relation(&tests[0], owner),
        Some(PythonRelationKind::InlineFactoryReturn)
    );
    Ok(())
}

#[test]
fn rebound_closure_before_return_stays_unlinked() -> Result<(), String> {
    let source = concat!(
        "def optional(f):\n",
        "    def conv(v):\n",
        "        return f(v)\n",
        "    conv = str\n",
        "    return conv\n"
    );
    let mut owners = extract_owners(Path::new("m.py"), source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("test_m.py"),
        "from m import optional\n\n\ndef test_conv():\n    assert optional(int)(3) == \"3\"\n",
    );
    let owner = conv_owner(&owners)?;
    assert_eq!(related_test_relation(&tests[0], owner), None);
    Ok(())
}

#[test]
fn sibling_nested_function_not_returned_stays_unlinked() -> Result<(), String> {
    let source = concat!(
        "def optional(f):\n",
        "    def conv(v):\n",
        "        return f(v)\n",
        "    def other(v):\n",
        "        return v\n",
        "    return conv\n"
    );
    let mut owners = extract_owners(Path::new("m.py"), source);
    apply_class_facts(&mut owners);
    let tests = extract_tests(
        Path::new("test_m.py"),
        "from m import optional\n\n\ndef test_conv():\n    assert optional(int)(\"\") is None\n",
    );
    let conv = conv_owner(&owners)?;
    let other = owners
        .iter()
        .find(|owner| owner.qualified_name == "optional.other")
        .ok_or_else(|| "optional.other missing".to_string())?;
    assert_eq!(
        related_test_relation(&tests[0], conv),
        Some(PythonRelationKind::InlineFactoryReturn)
    );
    assert_eq!(related_test_relation(&tests[0], other), None);
    Ok(())
}

/// The factory's name can stand for another function in the test: nothing
/// there runs the changed closure (#21866).
#[test]
fn another_function_of_the_factorys_name_stays_unlinked() -> Result<(), String> {
    let mut owners = extract_owners(Path::new("m.py"), OPTIONAL_SOURCE);
    apply_class_facts(&mut owners);
    let owner = conv_owner(&owners)?;
    let body = "\n\ndef test_conv():\n    assert optional(int)(\"\") is None\n";
    let local = "def optional(f):\n    return lambda v: None\n";
    for (label, header, linked) in [
        (
            "another module",
            "from other import optional\n".to_string(),
            false,
        ),
        ("the test file", local.to_string(), false),
        (
            "the test file after a star",
            format!("from m import *\n\n\n{local}"),
            false,
        ),
        (
            "a later import",
            "from m import *\nfrom other import optional\n".to_string(),
            false,
        ),
        (
            "two star imports",
            "from m import *\nfrom other import *\n".to_string(),
            false,
        ),
        ("nothing", "import pytest\n".to_string(), false),
        (
            "the owner's module",
            "from m import optional\n".to_string(),
            true,
        ),
        ("a star import", "from m import *\n".to_string(), true),
    ] {
        let tests = extract_tests(Path::new("test_m.py"), &format!("{header}{body}"));
        assert_eq!(
            related_test_relation(&tests[0], owner),
            linked.then_some(PythonRelationKind::InlineFactoryReturn),
            "{label}"
        );
    }
    Ok(())
}
