#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #17974: an exception pin on an earlier guard does not credit a later
//! line that nothing raising can follow.

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{LineIndex, no_raise_can_follow};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const TOTAL: &str = "def total(a, b):\n    if not isinstance(b, int):\n        raise TypeError(\"Expected an int\")\n    result = a + b\n    scaled = result * 3\n    return scaled\n";
const GUARD_TESTS: &str = "import pytest\nfrom lib import total\n\n\ndef test_ok():\n    assert total(1, 2)\n\n\ndef test_wrong_type():\n    with pytest.raises(TypeError, match=\"Expected an int\"):\n        total(1, \"x\")\n";

fn classify(source: &str, line: usize, old_line: &str, tests: &str) -> Result<Finding, String> {
    let file = Path::new("lib.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), tests);
    let new_line = source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("line {line} must exist"))?;
    classify_change_with_source(
        file,
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the change must produce a finding".to_string())
}

#[test]
fn an_earlier_guard_pin_does_not_credit_a_later_assignment() -> Result<(), String> {
    let finding = classify(TOTAL, 5, "    scaled = result * 2", GUARD_TESTS)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_continuation_line_of_a_plain_return_is_not_credited_either() -> Result<(), String> {
    let source = "def total(a, b):\n    if not isinstance(b, int):\n        raise TypeError(\"Expected an int\")\n    return (\n        (a + b)\n        and (a == 3)\n    )\n";
    let finding = classify(source, 6, "        and (a == 2)", GUARD_TESTS)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_exact_value_test_still_credits_the_later_assignment() -> Result<(), String> {
    let tests = "from lib import total\n\n\ndef test_total():\n    assert total(1, 2) == 6\n";
    let finding = classify(TOTAL, 5, "    scaled = result * 2", tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_raise_or_call_after_the_changed_line_keeps_the_exception_pin() -> Result<(), String> {
    // The pinned raise is after the changed line and depends on it.
    let later_raise = "def total(a, b):\n    limit = a + 3\n    if b > limit:\n        raise TypeError(\"Expected an int\")\n    return b\n";
    let finding = classify(later_raise, 2, "    limit = a + 2", GUARD_TESTS)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // A later call can raise the pinned message.
    let later_call = "def total(a, b):\n    limit = a + 3\n    return check(b, limit)\n";
    let finding = classify(later_call, 2, "    limit = a + 2", GUARD_TESTS)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn the_reading_gives_no_opinion_where_a_raise_can_follow() {
    // Plain tail: nothing can raise.
    assert!(no_raise_can_follow(TOTAL, 5));
    assert!(no_raise_can_follow(TOTAL, 4));
    // The guard header is followed by its own raise.
    assert!(!no_raise_can_follow(TOTAL, 2));
    // Inside a loop an earlier raise can run after the changed line.
    let looped = "def f(items):\n    total = 0\n    for item in items:\n        if total > 9:\n            raise ValueError(\"too many\")\n        total = total + 2\n    return total\n";
    assert!(!no_raise_can_follow(looped, 6));
    // A `try`, a `with`, a subscript, a division, a generator.
    for source in [
        "def f(a):\n    try:\n        b = a + 1\n    finally:\n        pass\n    return b\n",
        "def f(a, lock):\n    with lock:\n        b = a + 1\n    return b\n",
        "def f(a, table):\n    b = a + 1\n    return table[b]\n",
        "def f(a, n):\n    b = a + 1\n    return b / n\n",
        "def f(a):\n    b = a + 1\n    yield b\n",
        "def f(a):\n    b = a + 1\n    return g(b)\n",
        "def f(a):\n    b = a + 1\n    assert b\n    return b\n",
    ] {
        assert!(!no_raise_can_follow(source, 2), "{source}");
        assert!(!no_raise_can_follow(source, 3), "{source}");
    }
    // A continuation line is read from the first line of its statement.
    let call_head = "def f(a):\n    return g(\n        a + 1,\n    )\n";
    assert!(!no_raise_can_follow(call_head, 3));
    let plain_head = "def f(a):\n    return (\n        a + 1\n    )\n";
    assert!(no_raise_can_follow(plain_head, 3));
    // Module level, a class body and unparseable text: no opinion.
    assert!(!no_raise_can_follow("X = 1\n", 1));
    assert!(!no_raise_can_follow("class Cls:\n    x = 1\n", 2));
    assert!(!no_raise_can_follow("def f(:\n    x = 1\n", 2));
    // A method body is a function body.
    assert!(no_raise_can_follow(
        "class Cls:\n    def m(self):\n        x = 1\n        return x\n",
        3
    ));
}

#[test]
fn an_unpacking_target_can_raise() -> Result<(), String> {
    // `a, b = value` raises when the value does not fit the targets, so a
    // `raises` test can tell `a, b = (1,)` from `a, b = 1, 2`.
    for source in [
        "def f():\n    a, b = 1, 2\n    return a\n",
        "def f(pair):\n    first, *rest = pair\n    return first\n",
        "def f(pair):\n    (a, b) = pair\n    return a\n",
        "def f(pair):\n    total = 0\n    a, b = pair\n    return total\n",
        // A target list spread over several lines closes on the `=` line.
        "def f(pair):\n    total = 0\n    (\n        a,\n        b,\n    ) = pair\n    return total\n",
        "def f(pair):\n    total = 0\n    [\n        a,\n        b,\n    ] = pair\n    return total\n",
        // A second statement on the line is read too.
        "def f(pair):\n    total = 0; a, b = pair\n    return total\n",
    ] {
        assert!(!no_raise_can_follow(source, 2), "{source}");
    }
    // One target: a tuple value, an augmented product and a comparison.
    for source in [
        "def f(a):\n    pair = a, 2\n    return pair\n",
        "def f(a):\n    a *= 2\n    return a\n",
        "def f(a, b):\n    same = a == b\n    return same\n",
        "def f(a, b):\n    low = a <= b\n    return low\n",
        // A comma or star inside an annotation is not a target list.
        "def f(a):\n    x: \"A, B\" = a\n    return x\n",
        "def f(a):\n    x: \"*A\" = a\n    return x\n",
        // A `;` inside a string does not start a statement.
        "def f(a):\n    text = \"x; a, b = 1\"\n    return text\n",
        "def f(a):\n    one = 1; two = 2\n    return one\n",
    ] {
        assert!(no_raise_can_follow(source, 2), "{source}");
    }
    let source = "def f():\n    a, b = 1, 2\n    return a\n";
    let tests = "import pytest\nfrom lib import f\n\n\ndef test_f():\n    with pytest.raises(ValueError, match=\"not enough values to unpack\"):\n        f()\n";
    let finding = classify(source, 2, "    a, b = (1,)", tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The same edit on the closing line of a target list spread over lines.
    let spread = "def f():\n    (\n        a,\n        b,\n    ) = 1, 2\n    return a\n";
    assert!(!no_raise_can_follow(spread, 5), "{spread}");
    let finding = classify(spread, 5, "    ) = (1,)", tests)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// The line of an offset as the earlier reading counted it: the line breaks
/// before the offset, from the top of the text.
fn counted_line(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map_or(0, |head| head.matches('\n').count())
        + 1
}

#[test]
fn the_line_index_agrees_with_counting_from_the_top() {
    for source in [
        "",
        "\n",
        "x = 1",
        "a\n\nb\r\nc\n",
        "s = 'é\u{1F600}'\n# \u{4e2d}\n\n\ndef f():\n    return 1\n",
        TOTAL,
    ] {
        let lines = LineIndex::new(source);
        // Every byte offset, the ones inside a character and past the end too.
        for offset in 0..=source.len() + 3 {
            assert_eq!(
                lines.line_of(offset),
                counted_line(source, offset),
                "{source:?} at {offset}"
            );
        }
    }
}

#[test]
fn a_function_deep_in_a_long_file_reads_as_it_does_alone() {
    // 400 functions before and after: the answer for a line depends only on
    // its own function.
    let filler = |from: usize| -> String {
        (from..from + 400)
            .map(|index| format!("def pad{index}(a):\n    return a[{index}]\n\n\n"))
            .collect()
    };
    let before = filler(0);
    let source = format!("{before}{TOTAL}\n\n{}", filler(400));
    let shift = before.lines().count();
    for line in 1..=6 {
        assert_eq!(
            no_raise_can_follow(&source, shift + line),
            no_raise_can_follow(TOTAL, line),
            "line {line}"
        );
    }
    assert!(no_raise_can_follow(&source, shift + 5));
    assert!(!no_raise_can_follow(&source, shift + 2));
    // Inside a filler function a subscript follows.
    assert!(!no_raise_can_follow(&source, 2));
}

/// #17514: the character in front of a callee can be wider than one byte.
#[test]
fn a_call_is_read_after_a_wide_character() {
    for text in ["“load(x)", "→load(x)", "\u{3000}load(x)"] {
        assert!(super::line_can_raise(text), "{text}");
    }
    assert!(!super::line_can_raise("→return (x)"));
}
