//! Pins for the guard forms added for #17965 (RIPR-SPEC-0260, "Understood
//! guard forms"): a top-level `or`, `len(NAME) <op> N`, and `isinstance`
//! against builtin classes no scalar literal belongs to. Each form has rows
//! that stop crediting `exposed` and controls that keep it.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/shop.py";
const TEST_FILE: &str = "tests/test_shop.py";
const OLD: &str = "        return 10";

/// Classify line `line` of `owner` against one `assert size(..) == ..` test.
fn classify_line(
    owner: &str,
    line: usize,
    call: &str,
    expected: &str,
) -> Result<ExposureClass, String> {
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("owner has no line {line}"))?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!(
            "from src.shop import size\n\n\ndef test_size():\n    assert {call} == {expected}\n"
        ),
    );
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(OLD),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

/// An owner whose line 3 sits under `if {guard}:`.
fn guarded(guard: &str) -> String {
    format!("def size(x, y=0):\n    if {guard}:\n        return 11\n    return len(x)\n")
}

#[test]
fn an_or_guard_no_operand_of_which_holds_does_not_credit() -> Result<(), String> {
    let owner = guarded("x == \"a\" or x == \"b\"");
    assert_eq!(
        classify_line(&owner, 3, "size(\"abc\")", "3")?,
        ExposureClass::WeaklyExposed
    );
    // Either operand lets the input in.
    for call in ["size(\"a\")", "size(\"b\")"] {
        assert_eq!(
            classify_line(&owner, 3, call, "11")?,
            ExposureClass::Exposed,
            "{call}"
        );
    }
    // `and` binds tighter: the second operand is a conjunction.
    let mixed = guarded("x is None or x == \"b\" and y > 2");
    assert_eq!(
        classify_line(&mixed, 3, "size(\"b\", 1)", "1")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(&mixed, 3, "size(\"b\", 3)", "11")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify_line(&mixed, 3, "size(None, 0)", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_or_guard_with_an_operand_the_reader_cannot_read_keeps_credit() -> Result<(), String> {
    for guard in [
        // An attribute read may hold.
        "x == \"a\" or x.ready",
        "x.ready or x == \"a\"",
        // A call may hold, and may change what a later operand reads.
        "check(x) or x == \"a\"",
        "x == \"a\" or check(x)",
        // A conditional expression is not a disjunction of comparisons.
        "x == \"a\" or (y if x else 0)",
        // The second operand names a value no row binds.
        "x == \"a\" or x == LIMIT",
    ] {
        let owner = guarded(guard);
        assert_eq!(
            classify_line(&owner, 3, "size(\"abc\")", "3")?,
            ExposureClass::Exposed,
            "{guard}"
        );
    }
    // An `or` in brackets that groups one whole operand is read as that
    // operand's own condition (#17965; this row pinned it as unread before).
    for guard in [
        "(x == \"a\" or x == \"b\") and y > 2",
        "y > 2 and (x == \"a\" or x == \"b\")",
    ] {
        assert_eq!(
            classify_line(&guarded(guard), 3, "size(\"abc\")", "3")?,
            ExposureClass::WeaklyExposed,
            "{guard}"
        );
    }
    // `or` inside a string operand is text, not an operator.
    let quoted = guarded("x == \"a or b\"");
    assert_eq!(
        classify_line(&quoted, 3, "size(\"abc\")", "3")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(&quoted, 3, "size(\"a or b\")", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_or_condition_that_holds_takes_the_early_exit_and_the_chain_arm() -> Result<(), String> {
    // Every input satisfies the exit, so the line after it never runs.
    let exit =
        "def size(x, y=0):\n    if x is None or x == \"\":\n        return 0\n    return 11\n";
    assert_eq!(
        classify_line(exit, 4, "size(None)", "0")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(exit, 4, "size(\"\")", "0")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(exit, 4, "size(\"k\")", "11")?,
        ExposureClass::Exposed
    );
    // An `else` arm runs only when no operand holds.
    let chain = "def size(x, y=0):\n    if x == \"a\" or x == \"b\":\n        return 1\n    else:\n        return 11\n";
    assert_eq!(
        classify_line(chain, 5, "size(\"b\")", "1")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(chain, 5, "size(\"c\")", "11")?,
        ExposureClass::Exposed
    );
    // A true operand behind an unreadable one proves nothing: the first
    // operand may raise before the second is evaluated.
    let behind = "def size(x, y=0):\n    if x.ready or y == 0:\n        return 0\n    return 11\n";
    assert_eq!(
        classify_line(behind, 4, "size(\"k\", 0)", "0")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_length_comparison_is_read_for_strings_and_displays() -> Result<(), String> {
    let owner = guarded("len(x) > 5");
    assert_eq!(
        classify_line(&owner, 3, "size(\"abc\")", "3")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(&owner, 3, "size([1, 2])", "2")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(&owner, 3, "size(\"abcdef\")", "11")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify_line(&owner, 3, "size([1, 2, 3, 4, 5, 6])", "11")?,
        ExposureClass::Exposed
    );
    for (guard, short, long) in [
        ("len(x) >= 4", "\"abc\"", "\"abcd\""),
        ("len(x) == 4", "\"abc\"", "\"abcd\""),
        ("len(x) != 3", "\"abc\"", "\"abcd\""),
        ("len(x) < 3", "\"abc\"", "\"ab\""),
        ("len(x) <= 2", "\"abc\"", "\"ab\""),
        // A non-ASCII string counts characters, as Python does.
        ("len(x) > 3", "\"\u{e9}t\u{e9}\"", "\"\u{e9}t\u{e9}s\""),
    ] {
        let owner = guarded(guard);
        assert_eq!(
            classify_line(&owner, 3, &format!("size({short})"), "3")?,
            ExposureClass::WeaklyExposed,
            "{guard} {short}"
        );
        assert_eq!(
            classify_line(&owner, 3, &format!("size({long})"), "11")?,
            ExposureClass::Exposed,
            "{guard} {long}"
        );
    }
    Ok(())
}

#[test]
fn a_length_the_reader_cannot_count_keeps_credit() -> Result<(), String> {
    let owner = guarded("len(x) > 5");
    for argument in [
        // An escape spells one character with several.
        "\"a\\tb\"",
        // A set display drops equal elements; equal values can differ in text.
        "{1, 1.0}",
        "{True, 1}",
        // A computed value or element.
        "make()",
        "[1, make()]",
        "\"ab\" * 4",
        // Bytes and prefixed strings are not read.
        "b\"abc\"",
    ] {
        assert_eq!(
            classify_line(&owner, 3, &format!("size({argument})"), "3")?,
            ExposureClass::Exposed,
            "{argument}"
        );
    }
    for guard in [
        // The bound is not a literal count.
        "len(x) > y",
        "len(x) > -1",
        "len(x) > 5.0",
        "len(x) > len(\"abcdef\")",
        // Not a plain parameter.
        "len(x.name) > 5",
        "len(x[0]) > 5",
    ] {
        let owner = guarded(guard);
        assert_eq!(
            classify_line(&owner, 3, "size(\"abc\")", "3")?,
            ExposureClass::Exposed,
            "{guard}"
        );
    }
    // A rebound parameter or a shadowed `len` is not the call's literal.
    let rebound = "def size(x, y=0):\n    x = x * 4\n    if len(x) > 5:\n        return 11\n    return len(x)\n";
    assert_eq!(
        classify_line(rebound, 4, "size(\"abc\")", "12")?,
        ExposureClass::Exposed
    );
    let shadowed = "def len(value):\n    return 9\n\n\ndef size(x, y=0):\n    if len(x) > 5:\n        return 11\n    return len(x)\n";
    assert_eq!(
        classify_line(shadowed, 7, "size(\"abc\")", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_isinstance_guard_is_read_for_classes_no_scalar_literal_belongs_to() -> Result<(), String> {
    for class in [
        "bytes",
        "bytearray",
        "complex",
        "list",
        "tuple",
        "dict",
        "set",
        "frozenset",
        "(bytes, bytearray)",
        "(list, tuple)",
    ] {
        let owner = guarded(&format!("isinstance(x, {class})"));
        assert_eq!(
            classify_line(&owner, 3, "size(\"abc\")", "3")?,
            ExposureClass::WeaklyExposed,
            "{class}"
        );
    }
    // A tuple that names the literal's class lets it in.
    let mixed = guarded("isinstance(x, (bytes, str))");
    assert_eq!(
        classify_line(&mixed, 3, "size(\"abc\")", "11")?,
        ExposureClass::Exposed
    );
    // A bytes literal, a display and a project class are not decided.
    let bytes_guard = guarded("isinstance(x, bytes)");
    assert_eq!(
        classify_line(&bytes_guard, 3, "size(b\"abc\")", "11")?,
        ExposureClass::Exposed
    );
    let list_guard = guarded("isinstance(x, list)");
    assert_eq!(
        classify_line(&list_guard, 3, "size([1, 2])", "11")?,
        ExposureClass::Exposed
    );
    let project = guarded("isinstance(x, (bytes, Blob))");
    assert_eq!(
        classify_line(&project, 3, "size(\"abc\")", "3")?,
        ExposureClass::Exposed
    );
    // A module that rebinds the class name no longer names the builtin.
    let shadowed = "bytes = str\n\n\ndef size(x, y=0):\n    if isinstance(x, bytes):\n        return 11\n    return len(x)\n";
    assert_eq!(
        classify_line(shadowed, 6, "size(\"abc\")", "11")?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Classify line `line` of `owner` against the whole test module `test`.
fn classify_with_test(owner: &str, line: usize, test: &str) -> Result<ExposureClass, String> {
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("owner has no line {line}"))?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), test);
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(OLD),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

#[test]
fn a_shadowed_len_leaves_the_positive_length_test_unread() -> Result<(), String> {
    // The module's own `len` returns 1 for `""`, so `size("")` enters.
    for guard in ["len(x) > 0 or y", "len(x) > 0"] {
        let owner = format!(
            "def len(x):\n    return 1\n\n\ndef size(x, y=False):\n    if {guard}:\n        return 11\n    return 0\n"
        );
        assert_eq!(
            classify_line(&owner, 7, "size(\"\")", "10")?,
            ExposureClass::Exposed,
            "{guard}"
        );
    }
    // The builtin `len` is read in both spellings.
    for guard in ["len(x) > 0 or y", "len(x) > 0"] {
        let owner =
            format!("def size(x, y=False):\n    if {guard}:\n        return 11\n    return 0\n");
        assert_eq!(
            classify_line(&owner, 3, "size(\"\")", "0")?,
            ExposureClass::WeaklyExposed,
            "{guard}"
        );
    }
    Ok(())
}

#[test]
fn a_parametrized_list_is_not_counted() -> Result<(), String> {
    // The test body may grow the case's list before the call, so its length
    // at the call is not the decorator's.
    let owner = guarded("len(x) > 2");
    for setup in ["items.extend([2, 3])\n    ", ""] {
        let test = format!(
            "import pytest\nfrom src.shop import size\n\n\n@pytest.mark.parametrize(\"items\", [[1]])\ndef test_size(items):\n    {setup}assert size(items) == 10\n"
        );
        assert_eq!(
            classify_with_test(&owner, 3, &test)?,
            ExposureClass::Exposed,
            "{setup:?}"
        );
    }
    // The same holds for the emptiness forms: `[]` may hold an element by
    // the time the call runs.
    for guard in ["len(x) > 0", "x", "len(x) > 0 or y"] {
        let test = "import pytest\nfrom src.shop import size\n\n\n@pytest.mark.parametrize(\"items\", [[]])\ndef test_size(items):\n    items.extend([1])\n    assert size(items) == 10\n";
        assert_eq!(
            classify_with_test(&guarded(guard), 3, test)?,
            ExposureClass::Exposed,
            "{guard}"
        );
        assert_eq!(
            classify_line(&guarded(guard), 3, "size([])", "0")?,
            ExposureClass::WeaklyExposed,
            "{guard}"
        );
    }
    // A display the call spells is still counted.
    assert_eq!(
        classify_line(&owner, 3, "size([1])", "1")?,
        ExposureClass::WeaklyExposed
    );
    // A parametrized string cannot change in place.
    let test = "import pytest\nfrom src.shop import size\n\n\n@pytest.mark.parametrize(\"text\", [\"a\"])\ndef test_size(text):\n    assert size(text) == 1\n";
    assert_eq!(
        classify_with_test(&owner, 3, test)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_local_list_changed_before_the_call_keeps_credit() -> Result<(), String> {
    let owner = guarded("len(x) > 2");
    let test = "from src.shop import size\n\n\ndef test_size():\n    items = [1]\n    items.extend([2, 3])\n    assert size(items) == 10\n";
    assert_eq!(classify_with_test(&owner, 3, test)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn only_the_classes_an_isinstance_guard_names_must_be_builtins() -> Result<(), String> {
    // `-> list` on another function says nothing about `str`.
    let owner = "def collect() -> list:\n    return []\n\n\ndef size(x, y=0):\n    if isinstance(x, str):\n        return 11\n    return 0\n";
    assert_eq!(
        classify_line(owner, 7, "size(1)", "0")?,
        ExposureClass::WeaklyExposed
    );
    // A rebound class the guard does name leaves it unread.
    let owner = "def str(x):\n    return x\n\n\ndef size(x, y=0):\n    if isinstance(x, str):\n        return 11\n    return 0\n";
    assert_eq!(
        classify_line(owner, 7, "size(1)", "0")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_grouped_decimal_bound_is_read() -> Result<(), String> {
    assert_eq!(
        classify_line(&guarded("len(x) > 1_024"), 3, "size(\"abc\")", "3")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_line(&guarded("len(x) < 1_024"), 3, "size(\"abc\")", "10")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_display_is_answered_only_for_classes_no_display_belongs_to() -> Result<(), String> {
    // `[1]` is a list, so a guard that names a container class may hold.
    for guard in ["isinstance(x, list)", "isinstance(x, (str, list))"] {
        assert_eq!(
            classify_line(&guarded(guard), 3, "size([1])", "10")?,
            ExposureClass::Exposed,
            "{guard}"
        );
    }
    // No display is `bytes`, `complex` or a scalar class.
    for guard in ["isinstance(x, bytes)", "isinstance(x, (str, complex))"] {
        assert_eq!(
            classify_line(&guarded(guard), 3, "size([1])", "1")?,
            ExposureClass::WeaklyExposed,
            "{guard}"
        );
    }
    Ok(())
}
