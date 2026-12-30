#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #20142: an earlier `return` in any statement form keeps a changed line
//! from reading `exposed` unless the test input is shown to get past it.

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

/// `View.pairs` with `above` before the changed `return`, observed by
/// `pairs(argument)` through `r[key]`.
fn read(above: &str, argument: &str, returned: (&str, &str), key: &str) -> Result<Finding, String> {
    let (before, after) = returned;
    let after = format!("        return {after}");
    let source = format!("class View:\n    def pairs(self, xs):\n{above}{after}\n");
    let tests = format!(
        "from src.subject import View\n\ndef test_pairs():\n    r = View().pairs({argument})\n    assert r[{key}] == 1\n"
    );
    let file = Path::new("src/subject.py");
    classify_change_with_source(
        file,
        source.lines().count(),
        &after,
        Some(&format!("        return {before}")),
        &extract_owners(file, &source),
        &extract_tests(Path::new("tests/test_subject.py"), &tests),
        Some(&source),
    )
    .ok_or_else(|| "the changed return must produce a finding".to_string())
}

const DICT: (&str, &str) = ("{\"a\": 20, \"b\": 7}", "{\"a\": 10, \"b\": 7}");
const LIST: (&str, &str) = ("[20, 7]", "[10, 7]");

fn read_both(above: &str, argument: &str) -> Result<[Finding; 2], String> {
    Ok([
        read(above, argument, DICT, "\"a\"")?,
        read(above, argument, LIST, "0")?,
    ])
}

fn named(finding: &Finding) -> Vec<&str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|missing| missing.value.as_str())
        .collect()
}

fn says(finding: &Finding, text: &str) -> bool {
    finding.missing.iter().any(|missing| missing.contains(text))
}

const ONE_LINE_IF: &str = "        if xs: return [1, 2]\n";
const TWO_LINE_IF: &str = "        if xs:\n            return [1, 2]\n";
const FOR: &str = "        for x in xs:\n            return [x, 7]\n";
const MATCH: &str = "        match xs:\n            case [1, *_]:\n                return [1, 2]\n";

#[test]
fn an_earlier_exit_an_input_takes_withholds_credit_and_names_the_input() -> Result<(), String> {
    for (above, value) in [
        (ONE_LINE_IF, "not (xs)"),
        (TWO_LINE_IF, "not (xs)"),
        (FOR, "not (len(xs) > 0)"),
        ("        for x in xs: return [x, 7]\n", "not (len(xs) > 0)"),
        (MATCH, "not (xs matches [1, *_])"),
    ] {
        for finding in read_both(above, "[1, 2, 3]")? {
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{above}");
            assert_eq!(named(&finding), [value], "{above}");
        }
    }
    Ok(())
}

#[test]
fn an_input_that_gets_past_the_earlier_exit_keeps_credit() -> Result<(), String> {
    for above in [
        "",
        ONE_LINE_IF,
        TWO_LINE_IF,
        FOR,
        MATCH,
        "        for x in []:\n            return [x, 7]\n",
        "        match xs:\n            case [_, _] | 0:\n                return [1, 2]\n",
        "        for x in xs:\n            if x > 9:\n                return [x, 7]\n",
        "        def inner():\n            return 1\n",
    ] {
        for finding in read_both(above, "[]")? {
            assert_eq!(
                finding.class,
                ExposureClass::Exposed,
                "{above}\n{finding:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_exit_every_input_takes_names_no_input() -> Result<(), String> {
    for above in [
        "        return [1, 2]\n",
        "        raise ValueError\n",
        "        if xs:\n            return [1, 2]\n        else:\n            return [3, 4]\n",
        "        if True: return [1, 2]\n",
        "        while True:\n            return [1, 2]\n",
        "        for x in (1, 2):\n            return [x, 7]\n",
        "        match xs:\n            case []:\n                return [1, 2]\n            case _:\n                return [3, 4]\n",
    ] {
        for finding in read_both(above, "[]")? {
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{above}");
            assert!(named(&finding).is_empty(), "{above}\n{finding:?}");
            assert!(
                says(&finding, "leaves the owner on every input"),
                "{above}\n{finding:?}"
            );
        }
    }
    Ok(())
}

/// The issue's `except` row, and a `try` body that only may raise. A changed
/// list element under a `try` statement is already unread on its own, so the
/// dict form pins these.
#[test]
fn a_try_statement_exit_is_read_only_when_the_body_raises() -> Result<(), String> {
    let raises = "        try:\n            raise ValueError\n        except ValueError:\n            return [1, 2]\n";
    let finding = read(raises, "[]", DICT, "\"a\"")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        says(&finding, "leaves the owner on every input"),
        "{finding:?}"
    );
    let finally = "        try:\n            return [1, 2]\n        finally:\n            pass\n";
    let finding = read(finally, "[]", DICT, "\"a\"")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let may_raise = "        try:\n            int(\"4\")\n        except ValueError:\n            return [1, 2]\n";
    let finding = read(may_raise, "[]", DICT, "\"a\"")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// A loop or `match` exit the reader cannot decide is not a proof that the
/// line runs, and no input is invented for it.
#[test]
fn an_exit_no_input_is_shown_to_pass_is_not_exposed() -> Result<(), String> {
    for (above, argument) in [
        (
            "        for x in self.items:\n            return [x, 7]\n",
            "[]",
        ),
        (
            "        for x in sorted(xs):\n            return [x, 7]\n",
            "[]",
        ),
        (
            "        match xs:\n            case [low, high] if low > high:\n                return [1, 2]\n",
            "[1, 2]",
        ),
        (
            "        match self.kind:\n            case 1:\n                return [1, 2]\n",
            "[]",
        ),
    ] {
        for finding in read_both(above, argument)? {
            assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{above}");
            assert!(named(&finding).is_empty(), "{above}\n{finding:?}");
            assert!(
                says(&finding, "is shown to get past the preceding early exit"),
                "{above}\n{finding:?}"
            );
        }
    }
    Ok(())
}

/// An exit that is skipped, or that a sibling arm holds, is not in the way.
#[test]
fn an_exit_beside_the_changed_line_keeps_credit() -> Result<(), String> {
    let source =
        "def pairs(xs):\n    if xs:\n        return [1, 2]\n    else:\n        return [10, 7]\n";
    let file = Path::new("src/subject.py");
    let finding = classify_change_with_source(
        file,
        5,
        "        return [10, 7]",
        Some("        return [20, 7]"),
        &extract_owners(file, source),
        &extract_tests(
            Path::new("tests/test_subject.py"),
            "from src.subject import pairs\n\ndef test_pairs():\n    assert pairs([])[0] == 10\n",
        ),
        Some(source),
    )
    .ok_or_else(|| "the changed return must produce a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}
