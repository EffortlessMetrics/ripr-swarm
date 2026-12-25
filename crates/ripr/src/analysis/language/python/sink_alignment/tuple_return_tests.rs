#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for a changed element of a returned tuple (#20312): an assertion
//! placed on the other elements, or on the length, does not observe it.

use super::super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

fn classify(header: &str, old: &str, new: &str, body: &str) -> Result<ExposureClass, String> {
    let source = format!("{header}def triple(a, b, c):\n    {new}\n");
    let line = source.lines().count();
    let owners = extract_owners(Path::new("src/m.py"), &source);
    let body = body.replace('\n', "\n    ");
    let tests = extract_tests(
        Path::new("tests/test_m.py"),
        &format!("from src.m import triple\n\n\ndef test_triple():\n    {body}\n"),
    );
    classify_change_with_context(
        Path::new("src/m.py"),
        line,
        &format!("    {new}"),
        Some(&format!("    {old}")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "the changed return must produce a finding".to_string())
}

const FORMS: [(&str, &str); 2] = [
    ("return a, b, c", "return a, b, c + 1"),
    ("return (a, b, c)", "return (a, b, c + 1)"),
];

#[test]
fn an_assertion_on_unchanged_tuple_elements_does_not_observe_the_edit() -> Result<(), String> {
    for (old, new) in FORMS {
        for body in [
            "assert triple(1, 2, 3)[0] == 1",
            "assert triple(1, 2, 3)[-2] == 2",
            "assert triple(1, 2, 3)[:2] == (1, 2)",
            "assert len(triple(1, 2, 3)) == 3",
            "assert 3 == len(triple(1, 2, 3))",
            "out = triple(1, 2, 3)\nassert out[0] == 1",
        ] {
            assert_eq!(
                classify("", old, new, body)?,
                ExposureClass::WeaklyExposed,
                "{new}: {body}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_assertion_that_may_read_the_changed_element_keeps_the_credit() -> Result<(), String> {
    for (old, new) in FORMS {
        for body in [
            "assert triple(1, 2, 3)[2] == 4",
            "assert triple(1, 2, 3)[-1] == 4",
            "assert triple(1, 2, 3)[1:] == (2, 4)",
            "assert triple(1, 2, 3) == (1, 2, 4)",
            "out = triple(1, 2, 3)\nassert out[2] == 4",
            // Another order, and another sequence.
            "assert sorted(triple(9, 2, 3))[0] == 2",
            "assert triple(1, 2, 3)[0] == 1 and triple(1, 2, 3)[2] == 4",
        ] {
            assert_eq!(
                classify("", old, new, body)?,
                ExposureClass::Exposed,
                "{new}: {body}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_return_that_is_not_one_plain_tuple_keeps_the_credit() -> Result<(), String> {
    let body = "assert triple(1, 2, 3)[0] == 1";
    for (header, old, new) in [
        ("", "return (a, b, c)[::-1]", "return (a, b, c + 1)[::-1]"),
        ("", "return *a, b, c", "return *a, b, c + 1"),
        ("", "return a, b, c", "return a, b"),
        ("@flip\n", "return a, b, c", "return a, b, c + 1"),
    ] {
        assert_eq!(
            classify(header, old, new, body)?,
            ExposureClass::Exposed,
            "{header}{new}"
        );
    }
    Ok(())
}
