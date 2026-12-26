#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::probe_shape::classify_probe_shape;
use super::super::super::related_tests::related_test_candidates;
use super::*;

/// `check` with `first` as its first raise, and what the reading says about a
/// change on `line`.
fn reads(first: &str, line: usize, old: Option<&str>, test: &str) -> Option<MessagePinGap> {
    reads_in(first, line, old, test, "")
}

/// The same with `after` at the end of the module.
fn reads_in(
    first: &str,
    line: usize,
    old: Option<&str>,
    test: &str,
    after: &str,
) -> Option<MessagePinGap> {
    let source = format!(
        "def check(x, name):\n    if x < 0:\n{first}\n    if x > 9:\n        raise ValueError(\"too large by far\")\n    return x\n{after}"
    );
    let owner = extract_owners(Path::new("subject.py"), &source)
        .into_iter()
        .find(|owner| owner.name == "check")?;
    let tests = extract_tests(
        Path::new("tests/test_check.py"),
        &format!("import pytest\nfrom subject import check\n\n\ndef test_check():\n{test}"),
    );
    let candidates = related_test_candidates(&owner, &tests);
    assert!(!candidates.is_empty(), "{test}");
    let new = source.lines().nth(line - 1).unwrap_or_default().to_string();
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(&new).0, &new, old);
    python_other_raise_gap(old, &owner, Some(&source), line, &candidates, &focus)
}

const ONE_LINE: &str = "        raise ValueError(\"below the floor\")";
const SPREAD: &str = "        raise ValueError(\n            f\"{name} is below\"\n            \" the floor\"\n        )";
const LARGE: &str =
    "    with pytest.raises(ValueError, match=\"too large\"):\n        check(10, \"a\")\n";

#[test]
fn an_edit_inside_a_raise_no_pattern_matches_is_a_gap() {
    for (first, line) in [
        (ONE_LINE, 3),
        (SPREAD, 3),
        (SPREAD, 4),
        (SPREAD, 5),
        (SPREAD, 6),
    ] {
        let gap = reads(first, line, None, LARGE);
        assert!(
            gap.is_some_and(
                |gap| gap.reason.contains("`too large`") && gap.discriminator.contains("below")
            ),
            "{first} at {line}"
        );
    }
}

#[test]
fn a_pattern_that_may_reach_the_raise_keeps_its_credit() {
    for test in [
        // It matches the changed message.
        "    with pytest.raises(ValueError, match=\"the floor\"):\n        check(-1, \"a\")\n",
        // It may match across the value.
        "    with pytest.raises(ValueError, match=\"a is below\"):\n        check(-1, \"a\")\n",
        // It names no message, or a pattern that is not read.
        "    with pytest.raises(ValueError):\n        check(-1, \"a\")\n",
        "    with pytest.raises(ValueError, match=\"too (large|small)\"):\n        check(10, \"a\")\n",
        // No raise of the function says so.
        "    with pytest.raises(ValueError, match=\"unheard of\"):\n        check(10, \"a\")\n",
        // The text is compared after the block.
        "    with pytest.raises(ValueError, match=\"too large\") as exc:\n        check(10, \"a\")\n    assert str(exc.value) == \"too large by far\"\n",
        // The test catches the error itself.
        "    with pytest.raises(ValueError, match=\"too large\"):\n        try:\n            check(-1, \"a\")\n        except ValueError:\n            raise ValueError(\"too large\")\n",
        // One of two tests reaches it.
        "    with pytest.raises(ValueError, match=\"too large\"):\n        check(10, \"a\")\n    with pytest.raises(ValueError, match=\"is below\"):\n        check(-1, \"a\")\n",
    ] {
        assert!(reads(SPREAD, 4, None, test).is_none(), "{test}");
    }
}

#[test]
fn a_test_proven_to_reach_the_raise_keeps_its_credit() {
    // Every raise holds the pattern before the edit; `check(-1)` can only hit
    // the first one, so its new message fails the test (#17016).
    let reached =
        "    with pytest.raises(ValueError, match=\"too large\"):\n        check(-1, \"a\")\n";
    let old = Some("            \" and too large\"");
    assert!(reads(SPREAD, 5, old, reached).is_none());
    assert!(reads(ONE_LINE, 3, None, reached).is_none());
    // Without that proof the other raise may answer.
    let unread = "    with pytest.raises(ValueError, match=\"too large\"):\n        check(int(\"10\"), \"a\")\n";
    assert!(reads(SPREAD, 5, old, unread).is_some());
    assert!(reads(SPREAD, 5, old, LARGE).is_some());
}

#[test]
fn a_raise_that_cannot_be_read_keeps_its_credit() {
    for first in [
        // Caught and raised again with another text.
        "        try:\n            raise ValueError(\"below the floor\")\n        except ValueError:\n            raise ValueError(\"too large\")",
        // The message is a value, or one of two arguments.
        "        raise ValueError(name)",
        "        raise ValueError(f\"{name}\")",
        "        raise ValueError(\"below\", name)",
        // `str()` of a `KeyError` quotes the text; an unknown class may not keep it.
        "        raise KeyError(\"below the floor\")",
        "        raise Unknown(\"below the floor\")",
    ] {
        let line = if first.contains("try:") { 4 } else { 3 };
        assert!(reads(first, line, None, LARGE).is_none(), "{first}");
    }
}

#[test]
fn an_old_message_the_pattern_misses_needs_no_other_raise() {
    let elsewhere =
        "    with pytest.raises(ValueError, match=\"unheard of\"):\n        check(10, \"a\")\n";
    let old = Some("            \" the limit\"");
    assert!(reads(SPREAD, 5, old, elsewhere).is_some());
    let old = Some("            \" and unheard of\"");
    assert!(reads(SPREAD, 5, old, elsewhere).is_none());
}

#[test]
fn a_module_that_reads_its_namespace_keeps_the_builtin_class() {
    for (after, read) in [
        (
            "\n\ndef load(name, globals=None):\n    return name, globals\n",
            true,
        ),
        ("\n\ndef load(mod):\n    return mod.__dict__\n", true),
        ("\n\nglobals()[\"ValueError\"] = TypeError\n", false),
        ("\n\nglobals().update(ValueError=TypeError)\n", false),
        ("\n\nfrom errors import *\n", false),
    ] {
        assert_eq!(
            reads_in(ONE_LINE, 3, None, LARGE, after).is_some(),
            read,
            "{after}"
        );
    }
}
