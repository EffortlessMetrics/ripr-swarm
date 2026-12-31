#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A statement on the line of its `if` reads like one on its own line (#23490).

use super::classify::classify_change_with_source;
use super::one_line_body::changed_alone;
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

const FORMS: [&str; 10] = [
    "def f(num):\n    if num:\n        return EDIT\n    return []\n",
    "def f(num):\n    if num: return EDIT\n    return []\n",
    "def f(num):\n    while num: return EDIT\n    return []\n",
    "def f(num):\n    if not num: return []\n    else: return EDIT\n",
    "def f(num):\n    if num in ({':': 1}, ':', 3): return EDIT\n    return []\n",
    "def f(num):\n    if num:\n        return EDIT  # smallest first: a list\n    return []\n",
    "def f(num):\n    if num: return EDIT # note\n    return []\n",
    "def f(num):\n    if num:\n        size = 1; return EDIT\n    return []\n",
    "def f(num):\n    if num: size = '#;'; return EDIT;\n    return []\n",
    "def f(num):\n    return EDIT  # it's one\n",
];

#[test]
fn an_edit_the_check_cannot_see_earns_no_credit_on_any_line() -> Result<(), String> {
    for (value, check) in [
        (("[num, 1]", "[1, num]"), "sorted(f(3)) == [1, 3]"),
        (("[num, 1]", "[1, num]"), "set(f(3)) == {1, 3}"),
        (("[1, num]", "(1, num)"), "list(f(3)) == [1, 3]"),
        (("'Ab'", "'ab'"), "f(3).lower() == 'ab'"),
        (("' ab'", "'ab'"), "f(3).strip() == 'ab'"),
        (("{'a': 1, 'b': 2}", "{'a': 1, 'b': 3}"), "f(3)['a'] == 1"),
        (("(num, 4)", "(num, 5)"), "f(3)[0] == 3"),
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
        (("[num, 1]", "[1, num]"), "f(3) == [3, 1]"),
        (("[1, num]", "(1, num)"), "f(3) == [1, 3]"),
        (("'Ab'", "'ab'"), "f(3) == 'Ab'"),
        (("{'a': 1, 'b': 2}", "{'a': 1, 'b': 3}"), "f(3)['b'] == 2"),
        (("(num, 4)", "(num, 5)"), "f(3)[1] == 4"),
        (("num + 2", "num * 2"), "f(3) == 5"),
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
    let below = "def f(num):\n    match num:\n        case 1:\n            return EDIT\n        case _:\n            return 'x'\n";
    let beside =
        "def f(num):\n    match num:\n        case 1: return EDIT\n        case _: return 'x'\n";
    let later = "def f(num):\n    match num:\n        case 2: return 'x'\n        case 1 | 2: return EDIT\n    return ''\n";
    let edit = ("'one'", "'uno'");
    for source in [below, beside, later] {
        let missed = class_of(source, edit, "f(2) == 'x'")?;
        assert_eq!(missed, ExposureClass::WeaklyExposed, "{source}");
        let caught = class_of(source, edit, "f(1) == 'one'")?;
        assert_eq!(caught, ExposureClass::Exposed, "{source}");
    }
    // The pattern changed too, so the input `2` does show the edit.
    let pattern = "def f(num):\n    match num:\n        case EDIT: return 'one'\n        case _: return 'x'\n";
    let caught = class_of(pattern, ("2", "1"), "f(2) == 'one'")?;
    assert_eq!(caught, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn only_what_did_not_change_is_left_out() {
    for (old, new, alone) in [
        (
            "return 1  # a",
            "return 2  # b",
            Some(("return 1", "return 2")),
        ),
        ("return '#1'", "return '#2'", None),
        ("return 1", "return 2", None),
        (
            "a = 1; return 1",
            "a = 1; return 2",
            Some(("return 1", "return 2")),
        ),
        (
            "a = 1; return a",
            "a = 2; return a",
            Some(("a = 1", "a = 2")),
        ),
        // Both statements changed, or one came in, so neither stands alone.
        ("a = 1; return 1", "a = 2; return 2", None),
        ("return 1", "a = 2; return 1", None),
        (
            "if n: return 1 # a",
            "if m: return 2 # a",
            Some(("if n: return 1", "if m: return 2")),
        ),
        (
            "if n: a(); return 1 # a",
            "if n: a(); return 2",
            Some(("return 1", "return 2")),
        ),
        ("return ')' + 1) # a", "return ')' + 2) # a", None),
    ] {
        assert_eq!(changed_alone(old, new), alone, "{old} -> {new}");
    }
}

/// A later statement of the line hands the changed value on.
#[test]
fn a_value_the_next_statement_returns_keeps_its_credit() -> Result<(), String> {
    for source in [
        "def f(num):\n    size = EDIT; return size\n",
        "def f(num):\n    if num: size = EDIT; return size\n    return 0\n",
        "def f(num):\n    if num:\n        size = EDIT; size += 1; return size - 1  # note\n    return 0\n",
        "def f(num):\n    rows = []; rows.append(EDIT); return rows[0]\n",
    ] {
        let class = class_of(source, ("num + 2", "num * 2"), "f(3) == 5")?;
        assert_eq!(class, ExposureClass::Exposed, "{source}");
    }
    Ok(())
}
