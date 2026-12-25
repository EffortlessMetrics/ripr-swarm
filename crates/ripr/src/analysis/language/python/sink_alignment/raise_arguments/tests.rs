#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::*;
use super::same_class_raise_argument_edit;
use std::path::Path;

const OWNER_FILE: &str = "src/lib.py";
const OWNER: &str = "class Version:\n    @classmethod\n    def parse(cls, version):\n        if not isinstance(version, str):\n            raise TypeError(\"not expecting type '%s'\" % repr(version))\n        return cls()\n\n    def replace(self, **parts):\n        raise TypeError(\"bad part\")\n";
const OLD_RAISE: &str = "            raise TypeError(\"not expecting type '%s'\" % type(version))";

fn classify_line(
    line: usize,
    old_line: &str,
    source: &str,
    test_body: &str,
) -> Result<crate::domain::Finding, String> {
    let owners = extract_owners(Path::new(OWNER_FILE), source);
    let test_source = format!("import pytest\n\nfrom src.lib import Version\n\n\n{test_body}");
    let tests = extract_tests(Path::new("tests/test_lib.py"), &test_source);
    assert_eq!(tests.len(), 1, "fixture must parse its one test");
    let new_line = source
        .lines()
        .nth(line - 1)
        .ok_or("owner has no such line")?;
    classify::classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        None,
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

/// The python-semver shape: the test calls `parse` with a valid input and
/// pins the message of a different raise under `pytest.raises(TypeError)`.
const OTHER_RAISE_TEST: &str = "def test_replace_type_error():\n    version = Version.parse(\"1.2.3\")\n    with pytest.raises(TypeError) as actual:\n        version.replace(major=None)\n    assert str(actual.value) == \"bad part\"\n";

#[test]
fn a_raise_argument_edit_is_not_credited_from_the_class_name_or_a_parameter_name()
-> Result<(), String> {
    let finding = classify_line(5, OLD_RAISE, OWNER, OTHER_RAISE_TEST)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(
        finding.oracle_alignment.as_deref(),
        Some("changed_sink_token")
    );
    Ok(())
}

#[test]
fn a_guard_edit_above_the_raise_keeps_the_line_token_fallback() -> Result<(), String> {
    // Control: flipping the guard changes whether the raise fires, which an
    // error assertion can observe, so its reading is as it was.
    let flipped = OWNER.replace("if not isinstance", "if isinstance");
    let with_fix = classify_line(
        4,
        "        if not isinstance(version, str):",
        &flipped,
        OTHER_RAISE_TEST,
    )?;
    assert_eq!(with_fix.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_test_that_makes_the_owner_raise_keeps_its_credit() -> Result<(), String> {
    // Control: the `with` body calls the owner with an input that reaches the
    // edited raise; the owner-call branch credits it, not a line token.
    let finding = classify_line(
        5,
        OLD_RAISE,
        OWNER,
        "def test_parse_type_error():\n    with pytest.raises(TypeError, match=\"not expecting type '5'\"):\n        Version.parse(5)\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// The limit code of the finding for an edit of the message `replace` raises.
fn replace_message_edit(test_body: &str) -> Result<(ExposureClass, bool), String> {
    let finding = classify_line(9, "        raise TypeError(\"a part\")", OWNER, test_body)?;
    let mocked = finding
        .static_limit_kind
        .as_ref()
        .is_some_and(|kind| *kind == StaticLimitKind::MockedModule);
    Ok((finding.class, mocked))
}

#[test]
fn a_test_that_replaces_the_owner_is_not_named_as_the_test_to_strengthen() -> Result<(), String> {
    // The stand-in raises, whatever its class, so the edited raise never runs.
    for (raised, message) in [
        ("TypeError", "bad part"),
        ("ValueError", "bad part"),
        ("KeyError", "other"),
    ] {
        let body = format!(
            "def test_p():\n    def boom():\n        raise {raised}(\"{message}\")\n\n    version = Version()\n    version.replace = boom\n    with pytest.raises({raised}, match=\"{message}\"):\n        version.replace()\n"
        );
        assert_eq!(
            replace_message_edit(&body)?,
            (ExposureClass::StaticUnknown, true),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_leaves_the_owner_in_place_carries_no_stand_in_limit() -> Result<(), String> {
    // `parse` is replaced, not the changed `replace`.
    let (_, mocked) = replace_message_edit(
        "def test_p():\n    version = Version()\n    version.parse = None\n    with pytest.raises(TypeError):\n        version.replace()\n",
    )?;
    assert!(!mocked);
    Ok(())
}

#[test]
fn an_edit_inside_the_arguments_of_a_same_class_raise_is_read() {
    for (old, new) in [
        (
            "raise TypeError(\"bad %s\" % type(v))",
            "raise TypeError(\"bad %s\" % repr(v))",
        ),
        (
            "    raise TypeError(\"bad %s\" % type(v))",
            "    raise TypeError(\"bad %s\" - type(v))",
        ),
        (
            "raise TypeError(\"bad %s\" % type(v))",
            "raise TypeError(v)",
        ),
        ("raise TypeError", "raise TypeError(v)"),
        ("raise errors.Bad(a, b)", "raise errors.Bad(b, a)"),
        ("raise Bad(a) from err", "raise Bad(a, 1) from err"),
        ("raise Bad(code=1)", "raise Bad(code=2)"),
    ] {
        assert!(same_class_raise_argument_edit(old, new), "{old} -> {new}");
    }
}

#[test]
fn any_other_raise_edit_is_not_an_argument_edit() {
    for (old, new) in [
        // The class changes.
        ("raise TypeError(v)", "raise ValueError(v)"),
        ("raise errors.Bad(v)", "raise other.Bad(v)"),
        // The cause changes or appears.
        ("raise Bad(a) from err", "raise Bad(a) from None"),
        ("raise Bad(a)", "raise Bad(a) from err"),
        // Not a raise on both sides, or a re-raise.
        ("return Bad(a)", "raise Bad(a)"),
        ("raise", "raise Bad(a)"),
        ("if bad: raise Bad(a)", "if bad: raise Bad(b)"),
        // The raised expression is not a class name or a call of one.
        ("raise make(a)(b)", "raise make(a)(c)"),
        ("raise errors[0](a)", "raise errors[0](b)"),
        // Nothing changed, or a line that does not parse.
        ("raise Bad(a)", "raise Bad(a)"),
        ("raise Bad(a", "raise Bad(b"),
    ] {
        assert!(!same_class_raise_argument_edit(old, new), "{old} -> {new}");
    }
}
