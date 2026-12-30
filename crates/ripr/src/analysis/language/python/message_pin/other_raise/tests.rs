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
fn a_test_established_to_reach_the_raise_keeps_its_credit() {
    // Every raise holds the pattern before the edit; `check(-1)` can only hit
    // the first one, so its new message fails the test (#17016).
    let reached =
        "    with pytest.raises(ValueError, match=\"too large\"):\n        check(-1, \"a\")\n";
    let old = Some("            \" and too large\"");
    assert!(reads(SPREAD, 5, old, reached).is_none());
    assert!(reads(ONE_LINE, 3, None, reached).is_none());
    assert!(reads(SPREAD, 5, old, LARGE).is_some());
    // An input that is not read may reach the edited raise, so its credit
    // stays. Before a raise was added, only another one could answer.
    let unread = "    with pytest.raises(ValueError, match=\"too large\"):\n        check(int(\"10\"), \"a\")\n";
    assert!(reads(SPREAD, 5, old, unread).is_none());
    assert!(reads(SPREAD, 5, None, unread).is_some());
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

const POSITIVE: &str = "    raise ValueError(\"port must be positive\")";

/// What the reading says about `set_port`, whose first raise sits under
/// `guard` and said "port must be positive" when `edited`, or is new.
fn port_reads(guard: &str, edited: bool, sibling: &str, test: &str) -> Option<MessagePinGap> {
    let source = format!(
        "def set_port(port, retries):\n    {guard}\n        raise ValueError(\"port must be at least 1\")\n    if {sibling}:\n        raise ValueError(\"retries must be positive\")\n    return port\n"
    );
    let owner = extract_owners(Path::new("subject.py"), &source)
        .into_iter()
        .find(|owner| owner.name == "set_port")?;
    let tests = extract_tests(
        Path::new("tests/test_port.py"),
        &format!("import pytest\nfrom subject import set_port\n\n\ndef test_port():\n{test}"),
    );
    let candidates = related_test_candidates(&owner, &tests);
    assert!(!candidates.is_empty(), "{test}");
    let line = 2 + guard.lines().count();
    let new = source.lines().nth(line - 1).unwrap_or_default().to_string();
    assert!(new.contains("at least 1"), "{source}");
    let old = format!("    {POSITIVE}");
    let old = edited.then_some(old.as_str());
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(&new).0, &new, old);
    python_other_raise_gap(old, &owner, Some(&source), line, &candidates, &focus)
}

fn refuses(call: &str) -> String {
    format!("    with pytest.raises(ValueError, match=\"must be positive\"):\n        {call}\n")
}

#[test]
fn a_reach_that_is_not_read_withholds_no_credit_from_an_edit() {
    let good = "    assert set_port(1, 1) == 1\n";
    let bad = refuses("set_port(0, 1)");
    for guard in [
        "if port < 1:",
        "if not port:",
        "if port is None or port < 1:",
        "if port % 2 == 0:",
        "if port < 0.5:",
        "if retries:\n        pass\n    if port < 1:",
        "if port == 7:\n        return 7\n    elif port < 1:",
        "if port > 0:\n        pass\n    else:",
    ] {
        for test in [bad.clone(), format!("{good}{bad}")] {
            assert!(
                port_reads(guard, true, "retries < 0", &test).is_none(),
                "{guard}\n{test}"
            );
        }
        // The closest test that only the other raise answers.
        if guard.contains("% 2") {
            continue;
        }
        let other = format!("{good}{}", refuses("set_port(1, -1)"));
        assert!(
            port_reads(guard, true, "retries < 0", &other).is_some(),
            "{guard}"
        );
    }
    // Two bad arguments, each in its own block.
    let both = format!("{bad}{}", refuses("set_port(1, -1)"));
    assert!(port_reads("if port < 1:", true, "retries < 0", &both).is_none());
    // Every bad value of a loop.
    let looped = "    for bad in (0, -1):\n        with pytest.raises(ValueError, match=\"must be positive\"):\n            set_port(bad, 1)\n";
    assert!(port_reads("if port < 1:", true, "retries < 0", looped).is_none());
}

#[test]
fn an_added_raise_keeps_credit_only_where_no_other_raise_can_answer() {
    let good = "    assert set_port(1, 1) == 1\n";
    for (guard, sibling, call, read) in [
        // The call reaches the new raise first.
        ("if port < 1:", "retries < 0", "set_port(0, -1)", false),
        ("if not port:", "retries < 0", "set_port(0, -1)", false),
        // The guard is not read, yet the other raise is missed.
        ("if port % 2 == 0:", "retries < 0", "set_port(0, 1)", false),
        // The guard is not read and the other raise can answer.
        ("if port % 2 == 0:", "retries < 0", "set_port(1, -1)", true),
        ("if port % 2 == 0:", "retries % 2", "set_port(1, -1)", true),
        // The guard is read to be missed.
        ("if port < 1:", "retries < 0", "set_port(1, -1)", true),
    ] {
        let test = format!("{good}{}", refuses(call));
        let gap = port_reads(guard, false, sibling, &test);
        assert_eq!(gap.is_some(), read, "{guard} {sibling} {call}");
        if let Some(gap) = gap {
            assert_eq!(
                gap.reason.contains("another raise can answer it"),
                guard.contains('%'),
                "{}",
                gap.reason
            );
        }
    }
}
