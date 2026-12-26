#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for the loop fall-through entry rule (#17965).
//!
//! Each shape has a row that must stop crediting `exposed` (every observed
//! input returns from inside the search loop, so the fall-through line
//! after it never runs) and controls that must keep it: an input the loop
//! does not return for, and every loop the reader cannot fully read.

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

const FIND_AFTER: &str = "def find(xs, t):
    for i, x in enumerate(xs):
        if x == t:
            return i
    return -2
";
const FIND_AFTER_OLD: &str = "    return -1";

#[test]
fn a_fallthrough_no_observed_input_reaches_does_not_credit() -> Result<(), String> {
    // `2` is in `[1, 2]`, so the loop returns `1` and `return -2` never runs.
    let class = classify_at(
        FIND_AFTER,
        5,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2], 2) == 1"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_fallthrough_an_observed_input_reaches_keeps_credit() -> Result<(), String> {
    for assertion in [
        // The fall-through itself is pinned.
        "assert find([1, 2], 9) == -1",
        // One reaching input among several is enough.
        "assert find([1, 2], 2) == 1\n    assert find([1, 2], 9) == -1",
        // An empty sequence never enters the loop.
        "assert find([], 2) == -1",
        // A comparison the literal reader does not decide stays credited.
        "assert find([1, 2], \"2\") == 1",
    ] {
        let class = classify_at(FIND_AFTER, 5, FIND_AFTER_OLD, &test_of("find", assertion))?;
        assert_eq!(class, ExposureClass::Exposed, "{assertion}");
    }
    Ok(())
}

const FIND_ELSE: &str = "def find(xs, t):
    for i, x in enumerate(xs):
        if x == t:
            return i
    else:
        return -2
";

#[test]
fn a_for_else_no_observed_input_reaches_does_not_credit() -> Result<(), String> {
    let class = classify_at(
        FIND_ELSE,
        6,
        "        return -1",
        &test_of("find", "assert find([1, 2], 2) == 1"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    let entered = classify_at(
        FIND_ELSE,
        6,
        "        return -1",
        &test_of("find", "assert find([1, 2], 9) == -1"),
    )?;
    assert_eq!(entered, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_plain_iteration_and_reversed_comparison_read_the_same() -> Result<(), String> {
    let plain = "def find(xs, t):
    for x in xs:
        if x == t:
            return x
    return -2
";
    let class = classify_at(
        plain,
        5,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2], 2) == 2"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    let reversed = "def find(xs, t):
    for x in xs:
        if t == x:
            return x
    return -2
";
    let class = classify_at(
        reversed,
        5,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([\"a\", \"b\"], \"b\") == \"b\""),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_loop_the_reader_cannot_read_keeps_credit() -> Result<(), String> {
    // An extra statement in the loop body.
    let extra = "def find(xs, t):
    for i, x in enumerate(xs):
        if x == t:
            return i
        print(x)
    return -2
";
    let class = classify_at(
        extra,
        6,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2], 2) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // A `while` loop is not read.
    let while_loop = "def find(xs, t):
    i = 0
    while i < len(xs):
        if xs[i] == t:
            return i
        i += 1
    return -2
";
    let class = classify_at(
        while_loop,
        7,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2], 2) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // The sequence is not an owner parameter.
    let module_seq = "ITEMS = [1, 2]


def find(t):
    for x in ITEMS:
        if x == t:
            return x
    return -2
";
    let class = classify_at(
        module_seq,
        8,
        FIND_AFTER_OLD,
        &test_of("find", "assert find(2) == 2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // The key is rebound before the loop.
    let rebound = "def find(xs, t):
    t = 9
    for x in xs:
        if x == t:
            return x
    return -2
";
    let class = classify_at(
        rebound,
        6,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2], 2) == 2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // The `if` body is not a return, so the loop does not exit on a match.
    let stored = "def find(xs, t):
    for x in xs:
        if x == t:
            return_value = x
    return -2
";
    let class = classify_at(
        stored,
        5,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2], 2) == -2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // A preamble that may change the sequence in place.
    let mutated = "def find(xs, t):
    xs.remove(9)
    for x in xs:
        if x == t:
            return x
    return -2
";
    let class = classify_at(
        mutated,
        6,
        FIND_AFTER_OLD,
        &test_of("find", "assert find([1, 2, 9], 9) == -1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // A changed line that is not the fall-through return.
    let counted = "def count(xs, t):
    c = 0
    for x in xs:
        if x == t:
            c += 1
    return c
";
    let class = classify_at(
        counted,
        5,
        "    return c",
        &test_of("count", "assert count([1, 2], 2) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}
