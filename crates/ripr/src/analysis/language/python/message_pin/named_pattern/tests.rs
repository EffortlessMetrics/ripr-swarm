#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! The rows were compared with real `pytest` runs of both versions: a gap
//! passes on both.

use super::super::super::assertion_selection::PythonAssertionFocus;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::super::probe_shape::classify_probe_shape;
use super::super::super::related_tests::related_test_candidates;
use super::super::python_message_pin_gap;
use std::path::Path;

const OLD: &str = "        raise ValueError(\"bad value\")";
const NEW: &str = "        raise ValueError(\"bad item\")";

fn is_gap(first: &str, test: &str) -> Result<bool, String> {
    let source = format!(
        "def check(x):\n    if x > 9:\n        raise ValueError(\"{first}\")\n    if x < 0:\n{NEW}\n    return x\n"
    );
    let owner = extract_owners(Path::new("subject.py"), &source)
        .into_iter()
        .find(|owner| owner.name == "check")
        .ok_or("no owner")?;
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(NEW).0, NEW, Some(OLD));
    let test = format!("import re\n\nimport pytest\n\nfrom subject import check\n\n\n{test}");
    let tests = extract_tests(Path::new("tests/test_check.py"), &test);
    let candidates = related_test_candidates(&owner, &tests);
    if candidates.is_empty() {
        return Err(format!("no related test: {test}"));
    }
    let gap = python_message_pin_gap(
        NEW,
        Some(OLD),
        &owner,
        Some(&source),
        5,
        &candidates,
        &focus,
    );
    Ok(gap.is_some())
}

fn table(rows: &str, body: &str) -> String {
    format!("@pytest.mark.parametrize(\"x, want\", [{rows}])\ndef test_check(x, want):\n{body}")
}

/// A module constant that fits both messages, and a check of the caught error.
fn reads_again(check: &str) -> String {
    format!(
        "WANT = \"bad\"\n\n\ndef test_check():\n    with pytest.raises(ValueError, match=WANT) as error:\n        check(-1)\n    {check}\n"
    )
}

const RAISES: &str = "    with pytest.raises(ValueError, match=want):\n        check(x)\n";

#[test]
fn a_named_pattern_that_fits_both_messages_is_a_gap() -> Result<(), String> {
    let call = "    with pytest.raises(ValueError, match=want):\n        check(-1)\n";
    for test in [
        table("(-1, \"bad\")", RAISES),
        table("(-1, r\"^bad \\w+$\"), (-2, \"bad\")", RAISES),
        // A row that ends in the other `raise` pins nothing here either.
        table("(10, \"too big\"), (-1, \"bad\")", RAISES),
        table(
            "(-1, \"bad\")",
            &RAISES.replace("=want", "=re.escape(want)"),
        ),
        format!("def test_check():\n    want = \"bad\"\n{call}"),
        format!("WANT = \"bad\"\n\n\ndef test_check():\n{call}")
            .replace("match=want", "match=WANT"),
    ] {
        assert!(is_gap("too big", &test)?, "{test}");
    }
    Ok(())
}

#[test]
fn a_named_pattern_that_may_tell_the_messages_apart_is_no_gap() -> Result<(), String> {
    let call = "    with pytest.raises(ValueError, match=want):\n        check(-1)\n";
    for test in [
        table("(-1, \"bad v\")", RAISES),
        table("(-1, \"bad\"), (-2, \"bad value\")", RAISES),
        format!("def test_check():\n    want = \"bad v\"\n{call}"),
        format!("WANT = \"bad v\"\n\n\ndef test_check():\n{call}")
            .replace("match=want", "match=WANT"),
        // Not one known literal.
        table("(-1, PATTERN)", RAISES),
        table("(-1, \"bad\"), (10, None)", RAISES),
        table("(-1, \"bad\")", &format!("    want += \" v\"\n{RAISES}")),
        format!("def test_check():\n    want = \"bad\"\n    want = \"bad v\"\n{call}"),
        format!("def test_check():\n    want = pattern()\n{call}"),
        // The error is read again.
        reads_again("assert \"value\" in str(error.value)"),
        reads_again("assert str(error.value).endswith(\"value\")"),
        reads_again("assert error.match(\"value\")"),
        reads_again("text = str(error.value)\n    assert \"value\" in text"),
        table(
            "(-1, \"bad\")",
            &(RAISES.replace("want):", "want) as error:")
                + "    assert str(error.value) == \"bad value\"\n"),
        ),
    ] {
        assert!(!is_gap("too big", &test)?, "{test}");
    }
    Ok(())
}

/// Both branches raised the same text. The second row reaches the changed one.
#[test]
fn a_row_that_reaches_the_changed_raise_keeps_the_table() -> Result<(), String> {
    let test = table("(10, \"bad value\"), (-1, \"bad value\")", RAISES);
    assert!(!is_gap("bad value", &test)?);
    Ok(())
}
