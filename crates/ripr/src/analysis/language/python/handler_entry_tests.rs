#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for the `try` statement entry rule (#17965).
//!
//! Each shape has a row that must stop crediting `exposed` (no observed input
//! enters the clause) and controls that must keep it: an input that enters,
//! and every `try` body the reader cannot fully read.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/m.py";
const TEST_FILE: &str = "tests/test_m.py";

/// Classify 1-based `line` of `owner` against `test`, with the owner's
/// new-side source threaded in as the production diff path does.
fn classify_at(
    owner: &str,
    line: usize,
    old_line: &str,
    test: &str,
) -> Result<ExposureClass, String> {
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
        Some(old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

fn test_of(import: &str, assertion: &str) -> String {
    format!("from src.m import {import}\n\n\ndef test_k():\n    {assertion}\n")
}

const TO_INT: &str = "def to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        r = -2\n    return r\n";
const TO_INT_OLD: &str = "        r = -1";

#[test]
fn a_handler_no_observed_input_enters_does_not_credit() -> Result<(), String> {
    // `int("4")` completes, so `r = -2` never runs.
    let class = classify_at(
        TO_INT,
        5,
        TO_INT_OLD,
        &test_of("to_int", "assert to_int(\"4\") == 4"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_handler_an_observed_input_enters_keeps_credit() -> Result<(), String> {
    for assertion in [
        "assert to_int(\"x\") == -1",
        // One entering input among several is enough.
        "assert to_int(\"4\") == 4\n    assert to_int(\"x\") == -1",
        // Outcomes the reader does not decide stay credited.
        "assert to_int(\" 4 \") == 4",
        "assert to_int(\"-4\") == -4",
        "assert to_int(\"4.5\") == -1",
        "assert to_int(\"\\u0664\") == 4",
        "assert to_int(None) == -1",
        "assert to_int(VALUE) == 4",
    ] {
        let class = classify_at(TO_INT, 5, TO_INT_OLD, &test_of("to_int", assertion))?;
        assert_eq!(class, ExposureClass::Exposed, "{assertion}");
    }
    Ok(())
}

#[test]
fn a_return_in_the_try_body_reads_the_same() -> Result<(), String> {
    let owner = "def to_int(s):\n    try:\n        return int(s)\n    except ValueError:\n        return -2\n";
    let unentered = classify_at(
        owner,
        5,
        "        return -1",
        &test_of("to_int", "assert to_int(\"4\") == 4"),
    )?;
    assert_eq!(unentered, ExposureClass::WeaklyExposed);
    let entered = classify_at(
        owner,
        5,
        "        return -1",
        &test_of("to_int", "assert to_int(\"x\") == -1"),
    )?;
    assert_eq!(entered, ExposureClass::Exposed);
    Ok(())
}

const LOOK: &str = "TABLE = {\"a\": 1}\n\n\ndef look(k):\n    try:\n        return TABLE[k]\n    except KeyError:\n        return -1\n";

#[test]
fn a_lookup_of_a_held_key_never_enters_the_handler() -> Result<(), String> {
    let held = classify_at(
        LOOK,
        8,
        "        return 0",
        &test_of("look", "assert look(\"a\") == 1"),
    )?;
    assert_eq!(held, ExposureClass::WeaklyExposed);
    let missing = classify_at(
        LOOK,
        8,
        "        return 0",
        &test_of("look", "assert look(\"b\") == 0"),
    )?;
    assert_eq!(missing, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_table_that_may_change_keeps_credit() -> Result<(), String> {
    for (owner, line) in [
        // Another function stores a key.
        (
            "TABLE = {\"a\": 1}\n\n\ndef add(k):\n    TABLE[k] = 2\n\n\ndef look(k):\n    try:\n        return TABLE[k]\n    except KeyError:\n        return -1\n",
            12,
        ),
        (
            "TABLE = {\"a\": 1}\nTABLE.pop(\"a\")\n\n\ndef look(k):\n    try:\n        return TABLE[k]\n    except KeyError:\n        return -1\n",
            9,
        ),
        // Not a literal dict.
        (
            "TABLE = build()\n\n\ndef look(k):\n    try:\n        return TABLE[k]\n    except KeyError:\n        return -1\n",
            8,
        ),
        // A parameter of the same name replaces the module table.
        (
            "TABLE = {\"a\": 1}\n\n\ndef look(k, TABLE):\n    try:\n        return TABLE[k]\n    except KeyError:\n        return -1\n",
            8,
        ),
    ] {
        let assertion = if owner.contains("k, TABLE") {
            "assert look(\"a\", {}) == 0"
        } else {
            "assert look(\"a\") == 1"
        };
        let class = classify_at(owner, line, "        return 0", &test_of("look", assertion))?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    // A store the `else` clause depends on: `add("b")` makes `look("b")`
    // reach it, whether the store is plain, in a target list or annotated.
    for store in [
        "TABLE[k] = 2",
        "TABLE[k], other = 2, 3",
        "TABLE[k]: int = 2",
        "(TABLE[k]) = 2",
        "[TABLE[k], other] = 2, 3",
    ] {
        let owner = format!(
            "TABLE = {{\"a\": 1}}\n\n\ndef add(k):\n    {store}\n\n\ndef look(k):\n    try:\n        TABLE[k]\n    except KeyError:\n        return -1\n    else:\n        return 1\n"
        );
        let class = classify_at(
            &owner,
            14,
            "        return 0",
            &test_of("look", "assert look(\"b\") == 1"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{store}");
    }
    // Reads beside a comparison or in a call keep the table readable.
    for read in ["return TABLE[k] == 2", "return pick(TABLE[k], k)"] {
        let owner = format!(
            "TABLE = {{\"a\": 1}}\n\n\ndef peek(k):\n    {read}\n\n\ndef look(k):\n    try:\n        TABLE[k]\n    except KeyError:\n        return -1\n    else:\n        return 1\n"
        );
        let class = classify_at(
            &owner,
            14,
            "        return 0",
            &test_of("look", "assert look(\"b\") == -1"),
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{read}");
    }
    // A test that names the table may change it.
    let test = "from src import m\nfrom src.m import look\n\n\ndef test_k():\n    m.TABLE.clear()\n    assert look(\"a\") == 0\n";
    let class = classify_at(LOOK, 8, "        return 0", test)?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_try_body_the_reader_cannot_read_keeps_credit() -> Result<(), String> {
    for body in [
        // Another call can raise.
        "        r = parse(s)",
        "        check(s)\n        r = int(s)",
        "        r = int(s.strip())",
        "        r = int(s, 16)",
        "        r = int(s) + 1",
        "        r = int(s); check(s)",
        // The parameter no longer holds the bound value.
        "        s = other(s)\n        r = int(s)",
        // A nested block.
        "        if s is not None:\n            r = int(s)",
        // A name that is not a parameter.
        "        r = int(GLOBAL)",
    ] {
        let owner = format!(
            "def to_int(s):\n    r = 0\n    try:\n{body}\n    except ValueError:\n        r = -2\n    return r\n"
        );
        let line = owner.lines().count() - 1;
        let class = classify_at(
            &owner,
            line,
            TO_INT_OLD,
            &test_of("to_int", "assert to_int(\"4\") == 4"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_rebound_parameter_or_builtin_keeps_credit() -> Result<(), String> {
    for owner in [
        "def to_int(s):\n    s = s[1:]\n    try:\n        r = int(s)\n    except ValueError:\n        r = -2\n    return r\n",
        "def to_int(s):\n    for s in [\"x\"]:\n        try:\n            r = int(s)\n        except ValueError:\n            r = -2\n    return r\n",
        "def int(text):\n    raise ValueError(text)\n\n\ndef to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        r = -2\n    return r\n",
        "from fancy import int\n\n\ndef to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        r = -2\n    return r\n",
        // The `try` sits in a nested function with its own `s`.
        "def to_int(s):\n    def inner(s):\n        try:\n            r = int(s)\n        except ValueError:\n            r = -2\n        return r\n    return inner(\"x\")\n",
    ] {
        let line = owner
            .lines()
            .position(|line| line.trim() == "r = -2")
            .ok_or("owner has the edited line")?
            + 1;
        let old = owner
            .lines()
            .nth(line - 1)
            .ok_or("line")?
            .replace("-2", "-1");
        let class = classify_at(
            owner,
            line,
            &old,
            &test_of("to_int", "assert to_int(\"4\") == 4"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    Ok(())
}

#[test]
fn a_requested_fixture_that_names_the_table_keeps_credit() -> Result<(), String> {
    // The fixture empties the table, so `look("a")` enters the handler.
    let fixture = "import pytest\nfrom src import m\n\n\n@pytest.fixture\ndef empty():\n    m.TABLE.clear()\n";
    let test = "from src.m import look\n\n\ndef test_k(empty):\n    assert look(\"a\") == 0\n";
    for files in [
        vec![
            (OWNER_FILE, LOOK),
            (TEST_FILE, &*format!("{fixture}\n\n{test}")),
        ],
        vec![
            (OWNER_FILE, LOOK),
            ("tests/conftest.py", fixture),
            (TEST_FILE, test),
        ],
    ] {
        let (owners, tests) = super::fixtures_tests::workspace(&files);
        let class = classify_change_with_context(
            Path::new(OWNER_FILE),
            8,
            "        return -1",
            Some("        return 0"),
            &owners,
            &tests,
            PythonNoBehaviorContext::default(),
            Some(LOOK),
        )
        .map(|finding| finding.class)
        .ok_or("changed line should classify")?;
        assert_eq!(class, ExposureClass::Exposed, "{} file(s)", files.len());
    }
    Ok(())
}

const ELSE: &str = "def to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        return -1\n    else:\n        return r + 2\n";
const ELSE_OLD: &str = "        return r + 1";

#[test]
fn an_else_clause_every_observed_input_skips_does_not_credit() -> Result<(), String> {
    // `int("x")` raises, so the `else` clause never runs.
    let skipped = classify_at(
        ELSE,
        7,
        ELSE_OLD,
        &test_of("to_int", "assert to_int(\"x\") == -1"),
    )?;
    assert_eq!(skipped, ExposureClass::WeaklyExposed);
    let entered = classify_at(
        ELSE,
        7,
        ELSE_OLD,
        &test_of("to_int", "assert to_int(\"4\") == 5"),
    )?;
    assert_eq!(entered, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_else_of_an_if_or_a_loop_is_not_a_try_clause() -> Result<(), String> {
    for owner in [
        "def to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        r = 0\n    if r > 0:\n        return r\n    else:\n        return -2\n",
        "def to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        r = 0\n    for _ in range(r):\n        pass\n    else:\n        return -2\n",
    ] {
        let line = owner.lines().count();
        let class = classify_at(
            owner,
            line,
            "        return -1",
            &test_of("to_int", "assert to_int(\"x\") == -1"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    Ok(())
}

#[test]
fn a_line_after_the_try_statement_is_not_in_the_handler() -> Result<(), String> {
    let owner = "def to_int(s):\n    try:\n        r = int(s)\n    except ValueError:\n        r = -1\n    return r + 2\n";
    let class = classify_at(
        owner,
        6,
        "    return r + 1",
        &test_of("to_int", "assert to_int(\"4\") == 6"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_nested_statement_inside_the_handler_reads_through_the_handler() -> Result<(), String> {
    let owner = "def to_int(s, strict):\n    try:\n        r = int(s)\n    except ValueError:\n        if strict:\n            r = -2\n        else:\n            r = 0\n    return r\n";
    let class = classify_at(
        owner,
        6,
        "            r = -1",
        &test_of("to_int", "assert to_int(\"4\", True) == 4"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_hash_inside_a_quoted_value_does_not_hide_later_keys() -> Result<(), String> {
    // `"#"` is a value, not a comment: `"b"` is a key, so `look("b")` enters
    // the `else` clause and keeps its credit.
    for table in [
        "TABLE = {\"a\": \"#\", \"b\": 2}",
        "TABLE = {\n    \"a\": '#',  # first\n    \"b\": 2,\n}",
    ] {
        let owner = format!(
            "{table}\n\n\ndef look(k):\n    try:\n        TABLE[k]\n    except KeyError:\n        return -1\n    else:\n        return 1\n"
        );
        let line = owner.lines().count();
        let entered = classify_at(
            &owner,
            line,
            "        return 0",
            &test_of("look", "assert look(\"b\") == 1"),
        )?;
        assert_eq!(entered, ExposureClass::Exposed, "{table}");
        let skipped = classify_at(
            &owner,
            line,
            "        return 0",
            &test_of("look", "assert look(\"c\") == -1"),
        )?;
        assert_eq!(skipped, ExposureClass::WeaklyExposed, "{table}");
    }
    Ok(())
}

#[test]
fn a_match_capture_of_the_parameter_keeps_credit() -> Result<(), String> {
    // `case (True, s):` rebinds `s` to `"x"`, so `int(s)` raises although
    // the call passed `"4"`.
    let owner = "def to_int(s, flag, other):\n    match (flag, other):\n        case (True, s):\n            pass\n    try:\n        r = int(s)\n    except ValueError:\n        r = -2\n    return r\n";
    let class = classify_at(
        owner,
        8,
        "        r = -1",
        &test_of("to_int", "assert to_int(\"4\", True, \"x\") == -2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_else_clause_behind_a_returning_body_names_no_missing_input() -> Result<(), String> {
    // The body returns or raises, so no input reaches the `else` clause.
    // The reading stays weak, and the text must not ask for an input where
    // `int(s)` does not raise: `to_int("4")` already is one.
    let owner = "def to_int(s):\n    try:\n        return int(s)\n    except ValueError:\n        return -1\n    else:\n        return 2\n";
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(
        Path::new(TEST_FILE),
        &test_of("to_int", "assert to_int(\"4\") == 4"),
    );
    let finding = classify_change_with_context(
        Path::new(OWNER_FILE),
        7,
        "        return 2",
        Some("        return 1"),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .ok_or("changed line should classify")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let text = format!("{finding:?}");
    assert!(text.contains("runs under no input"), "{text}");
    assert!(!text.contains("does not raise\""), "{text}");
    assert!(!text.contains("Add a test input"), "{text}");
    Ok(())
}
