#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for a literal slice or negative index on a changed list literal
//! (#20312): the assertion credits the change exactly when a changed element
//! is among the elements the subscripts select.

use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::owners_tests::{extract_owners, extract_tests};
use super::list_subscript::selected_list_elements;
use crate::domain::ExposureClass;
use std::path::Path;

#[test]
fn a_literal_subscript_chain_selects_what_python_selects() {
    for (oracle, len, selected) in [
        ("assert triple(1, 2, 3)[:1] == [1]", 3, vec![0]),
        ("assert triple(1, 2, 3)[2:] == [3]", 3, vec![2]),
        ("assert triple(1, 2, 3)[::2] == [1, 3]", 3, vec![0, 2]),
        ("assert triple(1, 2, 3)[1:][1] == 3", 3, vec![2]),
        ("assert triple(1, 2, 3)[1:][0] == 3", 3, vec![1]),
        ("assert triple(1, 2, 3)[-1] == 3", 3, vec![2]),
        ("assert triple(1, 2, 3)[-3] == 1", 3, vec![0]),
        (
            "assert triple(1, 2, 3)[::-1] == [3, 3, 1]",
            3,
            vec![2, 1, 0],
        ),
        ("assert triple(1, 2, 3)[-3:-2] == [1]", 3, vec![0]),
        ("assert triple(1, 2, 3)[5:] == []", 3, vec![]),
        ("assert triple(1, 2, 3)[-9:2] == [1, 3]", 3, vec![0, 1]),
        ("assert triple(1, 2, 3)[2:0:-1] == [3, 3]", 3, vec![2, 1]),
        ("assert triple(1, 2, 3)[:-1] == [1, 3]", 3, vec![0, 1]),
        ("assert out[:1] == [1]", 3, vec![0]),
        ("assert box.items[1:] == [3, 3]", 3, vec![1, 2]),
        // The literal first, a message, a comment and a unittest call.
        ("assert [1] == triple(1, 2, 3)[:1]", 3, vec![0]),
        ("assert triple(1, 2, 3)[:1] == [1], \"first\"", 3, vec![0]),
        ("assert triple(1, 2, 3)[:1] == [1]  # head", 3, vec![0]),
        ("self.assertEqual(triple(1, 2, 3)[:1], [1])", 3, vec![0]),
        (
            "self.assertListEqual([1], triple(1, 2, 3)[:1], \"first\")",
            3,
            vec![0],
        ),
        // A string holding brackets is text.
        ("assert names(1)[:1] == [\"a[0]\"]", 2, vec![0]),
    ] {
        assert_eq!(
            selected_list_elements(oracle, len).map(|(_, positions)| positions),
            Some(selected),
            "{oracle}"
        );
    }
}

#[test]
fn an_assertion_outside_the_closed_form_is_not_resolved() {
    for oracle in [
        // A plain index keeps the reading it had.
        "assert triple(1, 2, 3)[1] == 3",
        "assert triple(1, 2, 3)[0][1] == 3",
        // An index Python would refuse, and a zero step.
        "assert triple(1, 2, 3)[-4] == 1",
        "assert triple(1, 2, 3)[::0] == []",
        // A bound that is not a decimal integer.
        "assert triple(1, 2, 3)[:n] == [1]",
        "assert triple(1, 2, 3)[:1 + 1] == [1, 3]",
        "assert triple(1, 2, 3)[\"k\"][:1] == [1]",
        // The expected side is not a literal, so it may be the changed list.
        "assert triple(1, 2, 3) == CASES[-1]",
        "assert out == CASES[:1]",
        "assert triple(1, 2, 3)[:1] == expected",
        "assert triple(1, 2, 3)[:1] == other(1)[:1]",
        // The subscripted value is not the whole operand.
        "assert len(triple(1, 2, 3)[:1]) == 1",
        "assert triple(1, 2, 3)[:1] + [9] == [1, 9]",
        "assert triple(1, 2, 3)[:1].count(1) == 1",
        "assert triple(1, 2, 3)[1:][0].bit_length() == 2",
        "assert triple(args[0], 2, 3)[:1] == [1]",
        // Not one plain equality.
        "assert triple(1, 2, 3)[:1] != [1]",
        "assert triple(1, 2, 3)[:1] == [1] or flag",
        "assert not triple(1, 2, 3)[:1] == [1]",
        "assert triple(1, 2, 3)[:1] == [1] == [1]",
        "assert 1 in triple(1, 2, 3)[:1]",
        "self.assertIn(1, triple(1, 2, 3)[:1])",
    ] {
        assert_eq!(selected_list_elements(oracle, 3), None, "{oracle}");
    }
}

/// Classify a one-line edit of `triple` against one test body.
fn classify_edit(old: &str, new: &str, body: &str) -> Result<ExposureClass, String> {
    let owner = format!("def triple(a, b, c):\n    {new}\n");
    let owners = extract_owners(Path::new("src/m.py"), &owner);
    let body = body.replace('\n', "\n    ");
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        &format!("from src.m import triple\n\n\ndef test_triple():\n    {body}\n"),
    );
    classify_change_with_context(
        Path::new("src/m.py"),
        2,
        &format!("    {new}"),
        Some(&format!("    {old}")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(&owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// Classify `return [a, b + 2, c]` (was `b + 1`) against one assertion.
fn classify(assertion: &str) -> Result<ExposureClass, String> {
    classify_edit("return [a, b + 1, c]", "return [a, b + 2, c]", assertion)
}

#[test]
fn a_slice_that_leaves_out_the_changed_element_does_not_credit() -> Result<(), String> {
    for assertion in [
        "assert triple(1, 2, 3)[:1] == [1]",
        "assert triple(1, 2, 3)[2:] == [3]",
        "assert triple(1, 2, 3)[::2] == [1, 3]",
        "assert triple(1, 2, 3)[1:][1] == 3",
        "assert triple(1, 2, 3)[-1] == 3",
        "assert [1] == triple(1, 2, 3)[:1]",
    ] {
        assert_eq!(
            classify(assertion)?,
            ExposureClass::WeaklyExposed,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn a_slice_or_negative_index_that_reads_the_changed_element_credits() -> Result<(), String> {
    for assertion in [
        "assert triple(1, 2, 3)[:2] == [1, 4]",
        "assert triple(1, 2, 3)[1:] == [4, 3]",
        "assert triple(1, 2, 3)[::-1] == [3, 4, 1]",
        "assert triple(1, 2, 3)[1:][0] == 4",
        // Read as another element before #20312, so a real catch lost credit.
        "assert triple(1, 2, 3)[-2] == 4",
        // Outside the closed form: the reading main already had.
        "assert triple(1, 2, 3)[1] == 4",
        "assert triple(1, 2, 3) == [1, 4, 3]",
    ] {
        assert_eq!(classify(assertion)?, ExposureClass::Exposed, "{assertion}");
    }
    Ok(())
}

/// #20603 review: positions count from the ends of the returned list, so they
/// are read only when the changed literal is all of it.
#[test]
fn a_literal_that_is_not_the_whole_returned_value_keeps_the_earlier_reading() -> Result<(), String>
{
    for (old, new, assertion, class) in [
        // The last element is the appended one.
        (
            "return [a, b, c] + [9]",
            "return [a, b, c + 1] + [9]",
            "assert triple(1, 2, 3)[-1] == 9",
            ExposureClass::WeaklyExposed,
        ),
        // The reversed list ends with the unchanged first element.
        (
            "return [a, b, c][::-1]",
            "return [a, b, c + 1][::-1]",
            "assert triple(1, 2, 3)[-1] == 1",
            ExposureClass::WeaklyExposed,
        ),
        // And starts with the changed one, which this assertion pins.
        (
            "return [a, b, c][::-1]",
            "return [a, b, c + 1][::-1]",
            "assert triple(1, 2, 3)[:1] == [4]",
            ExposureClass::Exposed,
        ),
        (
            "return [a, b, c][1:]",
            "return [a, b, c + 1][1:]",
            "assert triple(1, 2, 3)[:2] == [2, 4]",
            ExposureClass::Exposed,
        ),
        // A trailing comma inside the literal does not add an element.
        (
            "return [a, b, c,]",
            "return [a, b, c + 1,]",
            "assert triple(1, 2, 3)[-1] == 4",
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(
            classify_edit(old, new, assertion)?,
            class,
            "{new}: {assertion}"
        );
    }
    Ok(())
}

/// #20603 review: the subscripts name elements of the changed list only when
/// they read the owner's result itself, not a reordered copy of it.
#[test]
fn a_subscript_of_a_reordered_result_keeps_the_earlier_reading() -> Result<(), String> {
    for (body, class) in [
        (
            "assert sorted(triple(9, 2, 3))[-1] == 9",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert list(reversed(triple(1, 2, 3)))[-1] == 1",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert repr(triple(1, 2, 3))[:3] == \"[1,\"",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert sorted(triple(9, 2, 3))[:2] == [2, 4]",
            ExposureClass::Exposed,
        ),
        (
            "assert list(reversed(triple(1, 2, 3)))[:1] == [4]",
            ExposureClass::Exposed,
        ),
        (
            "x = sorted(triple(9, 2, 3))\nassert x[:2] == [2, 4]",
            ExposureClass::Exposed,
        ),
        (
            "x = triple(1, 2, 3)\nx.reverse()\nassert x[:1] == [4]",
            ExposureClass::Exposed,
        ),
        // The owner's own result, held in a local, is still read by position.
        (
            "x = triple(1, 2, 3)\nassert x[-1] == 4",
            ExposureClass::Exposed,
        ),
        (
            "x = triple(1, 2, 3)\nassert x[:1] == [1]",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        assert_eq!(
            classify_edit("return [a, b, c]", "return [a, b, c + 1]", body)?,
            class,
            "{body}"
        );
    }
    Ok(())
}
