#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::has_an_order;
use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

fn class(source: &str, old: &str, new: &str, calls: &[&str]) -> Result<ExposureClass, String> {
    let (file, test_file) = (Path::new("demo.py"), Path::new("tests/test_demo.py"));
    let at = source
        .lines()
        .position(|line| line.contains("EDIT"))
        .ok_or("the source must hold the edited line")?;
    let template = source.lines().nth(at).ok_or("the edited line")?;
    let (old_line, new_line) = (template.replace("EDIT", old), template.replace("EDIT", new));
    let source = source.replace("EDIT", new);
    let tests: String = calls
        .iter()
        .enumerate()
        .map(|(index, call)| format!("def test_{index}():\n    assert {call}\n\n\n"))
        .collect();
    let tests = format!("from demo import words\n\n\n{tests}");
    classify_change_with_context(
        file,
        at + 1,
        &new_line,
        Some(&old_line),
        &extract_owners(file, &source),
        &extract_tests(test_file, &tests),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| format!("{old} -> {new} must produce a finding"))
}

const WORDS: &str = "def words(low=None, high=None):\n    try:\n        if EDIT:\n            return 'in'\n    except TypeError:\n        return 'none'\n    return 'out'\n";

#[test]
fn issue_22186_none_defaults_are_not_credited_on_the_ordering_boundary() -> Result<(), String> {
    for (old, new) in [("low < high", "low <= high"), ("low > high", "low >= high")] {
        assert_eq!(
            class(WORDS, old, new, &["words() == 'none'"])?,
            ExposureClass::WeaklyExposed,
            "{old} -> {new}"
        );
    }
    Ok(())
}

#[test]
fn equal_ordered_literals_still_credit_the_ordering_boundary() -> Result<(), String> {
    let source = "def words(a, b):\n    if EDIT:\n        return 'in'\n    return 'out'\n";
    for (old, new, call) in [
        ("0 < 0", "0 <= 0", "words(0, 0) == 'in'"),
        (
            "\"a\" < \"a\"",
            "\"a\" <= \"a\"",
            "words(\"a\", \"a\") == 'in'",
        ),
    ] {
        assert_eq!(
            class(source, old, new, &[call])?,
            ExposureClass::Exposed,
            "{old} -> {new}"
        );
    }
    Ok(())
}

#[test]
fn equality_comparisons_still_credit_equal_none_operands() -> Result<(), String> {
    let source =
        "def words(low=None, high=None):\n    if EDIT:\n        return 'in'\n    return 'out'\n";
    assert_eq!(
        class(source, "low == high", "low != high", &["words() == 'out'"])?,
        ExposureClass::Exposed,
    );
    Ok(())
}

#[test]
fn has_an_order_matches_python_scalar_ordering() {
    for ordered in ["0", "1.5", "True", "False", "\"a\"", "'b'"] {
        assert!(has_an_order(ordered), "{ordered}");
    }
    for unordered in ["None", "[1]", "(1,)"] {
        assert!(!has_an_order(unordered), "{unordered}");
    }
}
