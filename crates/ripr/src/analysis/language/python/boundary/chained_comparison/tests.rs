#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #21999: which edits of a range check move one end, and which rebindings
//! leave an integer argument alone.
//! #22186: lone ordering comparisons with equal unordered literals.

use super::*;
use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

fn moved(old: &str, new: &str) -> Option<(String, String)> {
    MovedEnd::read(old, new).map(|read| read.operands())
}

#[test]
fn one_moved_end_is_read() {
    let pair = |left: &str, right: &str| Some((left.to_owned(), right.to_owned()));
    for (old, new, expected) in [
        ("if 0 <= v < 10:", "if 0 <= v <= 10:", pair("v", "10")),
        (
            "if not 0 <= v < 10:",
            "if not 0 <= v <= 10:",
            pair("v", "10"),
        ),
        (
            "if not (0 <= v < 10):",
            "if not (0 < v < 10):",
            pair("0", "v"),
        ),
        ("if lo < v < hi:", "if lo <= v < hi:", pair("lo", "v")),
        ("while -1 < v < 9:", "while -1 <= v < 9:", pair("-1", "v")),
        (
            "if 0 <= v and v < 10:",
            "if 0 <= v and v <= 10:",
            pair("v", "10"),
        ),
        (
            "return 1 if 0 <= v < 10 else 2",
            "return 1 if 0 <= v <= 10 else 2",
            pair("v", "10"),
        ),
    ] {
        assert_eq!(moved(old, new), expected, "{old} -> {new}");
    }
}

#[test]
fn any_other_edit_is_not_read() {
    for (old, new) in [
        ("elif 0 <= v < 10:", "elif 0 <= v <= 10:"),
        ("if v < 10:", "if v <= 10:"),
        ("if 0 <= v < 10:", "if 0 <= v < 10:"),
        ("if 0 <= v < 10:", "if 0 < v <= 10:"),
        ("if 0 <= v < 10:", "if 0 <= v > 10:"),
        ("if 0 <= v < 10:", "if 0 <= v <= 9:"),
        ("if 0 <= v < 10:", "if 0 <= w <= 10:"),
        ("if 0 <= v < 10:", "if not 0 <= v <= 10:"),
        ("if 0 <= v and v < 10:", "if 0 <= v or v <= 10:"),
        (
            "return 1 if 0 <= v < 10 else 2",
            "return 3 if 0 <= v <= 10 else 2",
        ),
        ("if 0 <= v or v < 10:", "if 0 <= v or v <= 10:"),
        ("if flag and 0 <= v < 10:", "if flag and 0 <= v <= 10:"),
        ("if 0 <= f(v) < 10:", "if 0 <= f(v) <= 10:"),
        ("if 0 <= self.v < 10:", "if 0 <= self.v <= 10:"),
        ("if 0 <= v < 1e999:", "if 0 <= v <= 1e999:"),
    ] {
        assert_eq!(moved(old, new), None, "{old} -> {new}");
    }
}

#[test]
fn only_a_conversion_in_place_keeps_an_integer() -> Result<(), String> {
    for (body, expected) in [
        ("    value = int(value)\n", true),
        (
            "    try:\n        value = int(value)\n    except ValueError:\n        return 0\n",
            true,
        ),
        ("    value = float(value)\n    value = int(value)\n", true),
        ("    pass\n", false),
        ("    value = abs(value)\n", false),
        ("    value = int(value, 16)\n", false),
        ("    value = int(other)\n", false),
        ("    value = int(value)\n    value += 1\n", false),
        ("    value = int(value)\n    value = 3\n", false),
        (
            "    value = int(value)\n    for value in range(3):\n        pass\n",
            false,
        ),
        ("    value = int(value)\n    del value\n", false),
        (
            "    value = int(value)\n    if (value := 3):\n        pass\n",
            false,
        ),
        (
            "    value = int(value)\n    with open(\"f\") as value:\n        pass\n",
            false,
        ),
        ("    int = round\n    value = int(value)\n", false),
        ("    int: object = bool\n    value = int(value)\n", false),
        ("    int, other = bool, 1\n    value = int(value)\n", false),
        (
            "    value = int(value)\n    def inner():\n        nonlocal value\n        value = 3\n    inner()\n",
            false,
        ),
    ] {
        let source = format!("def words(value, other=1):\n{body}    return value\n");
        let owners = extract_owners(Path::new("m.py"), &source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "words")
            .ok_or("owner extracts")?;
        assert_eq!(
            integer_kept_by_rebinding(&source, owner, "value"),
            expected,
            "{body}"
        );
    }
    Ok(())
}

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
