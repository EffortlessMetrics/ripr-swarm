#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A statement on the line of its `if` reads like one on its own line (#23490).

use super::classify::classify_change_with_source;
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

/// The class of `value` made `new` where `EDIT` stands in the source.
fn class_of(source: &str, value: (&str, &str), check: &str) -> Result<ExposureClass, String> {
    let (file, test_file) = (Path::new("src/m.py"), Path::new("tests/test_m.py"));
    let at = source
        .lines()
        .position(|line| line.contains("EDIT"))
        .ok_or("the source must hold the edited line")?;
    let old = source.lines().nth(at).ok_or("the edited line")?;
    let old = old.replace("EDIT", value.0);
    let source = source.replace("EDIT", value.1);
    let new = source.lines().nth(at).ok_or("the edited line")?;
    let test = format!("from src.m import f\n\n\ndef test_f():\n    assert {check}\n");
    classify_change_with_source(
        file,
        at + 1,
        new,
        Some(&old),
        &extract_owners(file, &source),
        &extract_tests(test_file, &test),
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| format!("no finding: {source}"))
}

const FORMS: [&str; 5] = [
    "def f(n):\n    if n:\n        return EDIT\n    return []\n",
    "def f(n):\n    if n: return EDIT\n    return []\n",
    "def f(n):\n    while n: return EDIT\n    return []\n",
    "def f(n):\n    if not n: return []\n    else: return EDIT\n",
    "def f(n):\n    if n in ({':': 1}, ':', 3): return EDIT\n    return []\n",
];

#[test]
fn an_edit_the_check_cannot_see_earns_no_credit_on_any_line() -> Result<(), String> {
    for (value, check) in [
        (("[n, 1]", "[1, n]"), "sorted(f(3)) == [1, 3]"),
        (("[n, 1]", "[1, n]"), "set(f(3)) == {1, 3}"),
        (("[1, n]", "(1, n)"), "list(f(3)) == [1, 3]"),
        (("'Ab'", "'ab'"), "f(3).lower() == 'ab'"),
        (("' ab'", "'ab'"), "f(3).strip() == 'ab'"),
        (("{'a': 1, 'b': 2}", "{'a': 1, 'b': 3}"), "f(3)['a'] == 1"),
        (("(n, 4)", "(n, 5)"), "f(3)[0] == 3"),
    ] {
        for form in FORMS {
            let class = class_of(form, value, check)?;
            assert_eq!(class, ExposureClass::WeaklyExposed, "{form}: {check}");
        }
    }
    Ok(())
}

#[test]
fn an_edit_the_check_sees_keeps_its_credit_on_any_line() -> Result<(), String> {
    for (value, check) in [
        (("[n, 1]", "[1, n]"), "f(3) == [3, 1]"),
        (("[1, n]", "(1, n)"), "f(3) == [1, 3]"),
        (("'Ab'", "'ab'"), "f(3) == 'Ab'"),
        (("{'a': 1, 'b': 2}", "{'a': 1, 'b': 3}"), "f(3)['b'] == 2"),
        (("(n, 4)", "(n, 5)"), "f(3)[1] == 4"),
        (("n + 2", "n * 2"), "f(3) == 5"),
    ] {
        for form in FORMS {
            let class = class_of(form, value, check)?;
            assert_eq!(class, ExposureClass::Exposed, "{form}: {check}");
        }
    }
    Ok(())
}

/// `case 1: return 'one'` is not run for the input `2`.
#[test]
fn an_arm_beside_its_case_is_read_like_one_below_it() -> Result<(), String> {
    let below = "def f(n):\n    match n:\n        case 1:\n            return EDIT\n        case _:\n            return 'x'\n";
    let beside =
        "def f(n):\n    match n:\n        case 1: return EDIT\n        case _: return 'x'\n";
    let later = "def f(n):\n    match n:\n        case 2: return 'x'\n        case 1 | 2: return EDIT\n    return ''\n";
    let edit = ("'one'", "'uno'");
    for source in [below, beside, later] {
        let missed = class_of(source, edit, "f(2) == 'x'")?;
        assert_eq!(missed, ExposureClass::WeaklyExposed, "{source}");
        let caught = class_of(source, edit, "f(1) == 'one'")?;
        assert_eq!(caught, ExposureClass::Exposed, "{source}");
    }
    // The pattern changed too, so the input `2` does show the edit.
    let pattern =
        "def f(n):\n    match n:\n        case EDIT: return 'one'\n        case _: return 'x'\n";
    let caught = class_of(pattern, ("2", "1"), "f(2) == 'one'")?;
    assert_eq!(caught, ExposureClass::Exposed);
    Ok(())
}
