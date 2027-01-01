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

const COUNT_IN_LOOP: &str = "def count(xs):
    c = 0
    for x in xs:
        if x < 0:
            c += 11
        c += 1
    return c
";
const COUNT_IN_LOOP_OLD: &str = "            c += 10";

#[test]
fn an_in_loop_if_no_observed_element_satisfies_does_not_credit() -> Result<(), String> {
    // No element of `[1, 2]` is `< 0`, so `c += 11` never runs.
    let class = classify_at(
        COUNT_IN_LOOP,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([1, 2]) == 2"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    // An empty sequence never enters the loop at all.
    let class = classify_at(
        COUNT_IN_LOOP,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([]) == 0"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn an_in_loop_if_an_observed_element_satisfies_keeps_credit() -> Result<(), String> {
    for assertion in [
        // `-5` satisfies `x < 0`, so the changed line runs and is pinned.
        "assert count([1, -5]) == 13",
        // One entering element among several is enough.
        "assert count([1, 2]) == 2\n    assert count([3, -1]) == 13",
    ] {
        let class = classify_at(
            COUNT_IN_LOOP,
            5,
            COUNT_IN_LOOP_OLD,
            &test_of("count", assertion),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{assertion}");
    }
    Ok(())
}

#[test]
fn an_in_loop_if_enumerated_reversed_and_equality_read_the_same() -> Result<(), String> {
    let enumerated = "def count(xs):
    c = 0
    for i, x in enumerate(xs):
        if 0 > x:
            c += 11
        c += 1
    return c
";
    let class = classify_at(
        enumerated,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([1, 2]) == 2"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    let words = "def count(xs):
    c = 0
    for x in xs:
        if x == \"neg\":
            c += 11
        c += 1
    return c
";
    let class = classify_at(
        words,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([\"a\", \"b\"]) == 2"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn an_in_loop_if_the_reader_cannot_read_keeps_credit() -> Result<(), String> {
    // A statement before the `if` may rebind the element first.
    let rebound_first = "def count(xs):
    c = 0
    for x in xs:
        y = x
        if x < 0:
            c += 11
        c += 1
    return c
";
    let class = classify_at(
        rebound_first,
        6,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([1, 2]) == 2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // The loop body changes the sequence it iterates.
    let mutated = "def count(xs):
    c = 0
    for x in xs:
        if x < 0:
            c += 11
        xs.append(-1)
    return c
";
    let class = classify_at(
        mutated,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([1, 2]) == 22"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // A condition this reader does not decide: a call, an `or`, a kind the
    // ordering reader cannot order, and a comparison against a parameter.
    for owner in [
        "def count(xs):\n    c = 0\n    for x in xs:\n        if x.bit_length() > 5:\n            c += 11\n        c += 1\n    return c\n",
        "def count(xs):\n    c = 0\n    for x in xs:\n        if x < 0 or x > 100:\n            c += 11\n        c += 1\n    return c\n",
        "def count(xs):\n    c = 0\n    for x in xs:\n        if x < 0:\n            c += 11\n        c += 1\n    return c\n",
    ] {
        let assertion = if owner.contains("bit_length") {
            "assert count([1, 2]) == 2"
        } else {
            "assert count([\"a\", \"b\"]) == 2"
        };
        let class = classify_at(owner, 5, COUNT_IN_LOOP_OLD, &test_of("count", assertion))?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    let param_bound = "def count(xs, t):
    c = 0
    for x in xs:
        if x == t:
            c += 11
        c += 1
    return c
";
    let class = classify_at(
        param_bound,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([1, 2], 9) == 2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // The changed line sits in the `if` arm's `else`, not the arm itself.
    let else_arm = "def count(xs):
    c = 0
    for x in xs:
        if x < 0:
            c += 1
        else:
            c += 11
    return c
";
    let class = classify_at(
        else_arm,
        7,
        "            c += 10",
        &test_of("count", "assert count([1, 2]) == 22"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // A non-literal row binds no elements to decide over.
    let class = classify_at(
        COUNT_IN_LOOP,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count(values) == 2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_in_loop_if_with_a_non_ascii_name_is_read_without_a_panic() -> Result<(), String> {
    // The comparison scan walks bytes, so a name such as `límite` must not be
    // split inside a character. Its value is not a literal: credit stays.
    let owner = "def count(xs, límite):
    c = 0
    for x in xs:
        if x < límite:
            c += 11
        c += 1
    return c
";
    let class = classify_at(
        owner,
        5,
        COUNT_IN_LOOP_OLD,
        &test_of("count", "assert count([1, 2], 0) == 2"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_in_loop_if_after_any_change_to_the_sequence_keeps_credit() -> Result<(), String> {
    // Each owner changes the list it iterates without writing `xs.` or `xs[`,
    // so `-5` reaches the arm and the test pins the changed line.
    let plain = "    for x in xs:\n        if x < 0:\n            c += 11\n        c += 1\n";
    let helper = "\n\ndef add(v):\n    v.append(-5)\n";
    for (preamble, line, tail, module) in [
        ("    add(xs)\n", 6, "", helper),
        ("    ys = xs\n    ys.append(-5)\n", 7, "", ""),
        ("    list.append(xs, -5)\n", 6, "", ""),
        ("    (xs).append(-5)\n", 6, "", ""),
        ("    xs [0] = -5\n", 6, "", ""),
        // The name is not the only argument, or the callee is a method that
        // shares a builtin's name.
        ("    print(xs, add(xs))\n", 6, "", helper),
        ("    c = 0 * bag.len(xs)\n", 6, "", ""),
        // Inside the loop body, after the `if`.
        ("", 5, "        add(xs)\n", helper),
    ] {
        let owner =
            format!("def count(xs):\n    c = 0\n{preamble}{plain}{tail}    return c\n{module}");
        let class = classify_at(
            &owner,
            line,
            COUNT_IN_LOOP_OLD,
            &test_of("count", "assert count([1]) == 13"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    // Inside another loop, a change after this loop runs before its next pass.
    let nested = "def count(xs):
    c = 0
    while c < 9:
        for x in xs:
            if x < 0:
                c += 11
            c += 1
        xs.append(-5)
    return c
";
    let class = classify_at(
        nested,
        6,
        "                c += 10",
        &test_of("count", "assert count([1]) == 14"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_in_loop_if_beside_a_read_only_builtin_still_does_not_credit() -> Result<(), String> {
    for preamble in [
        "    n = len(xs)\n",
        "    print( xs )\n",
        "    ys = sorted(xs)\n",
        "    # xs.append(-5)\n",
        // Other names that contain `xs`, and an attribute of that name.
        "    boxs = maxs(self.xs)\n",
    ] {
        let owner = format!(
            "def count(xs):\n    c = 0\n{preamble}    for x in xs:\n        if x < 0:\n            c += 11\n        c += len(xs)\n    return c\n"
        );
        let class = classify_at(
            &owner,
            6,
            COUNT_IN_LOOP_OLD,
            &test_of("count", "assert count([1]) == 1"),
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{owner}");
    }
    Ok(())
}

#[test]
fn a_loop_through_a_rebound_builtin_keeps_credit() -> Result<(), String> {
    // `enumerate` here yields the negated elements, and `len` appends one.
    for (rebound, preamble, iterable, line) in [
        (
            "def enumerate(v):\n    return [(0, -x) for x in v]\n",
            "",
            "enumerate(xs)",
            8,
        ),
        (
            "def len(v):\n    v.append(-5)\n",
            "    len(xs)\n",
            "enumerate(xs)",
            9,
        ),
    ] {
        let owner = format!(
            "{rebound}\ndef count(xs):\n    c = 0\n{preamble}    for i, x in {iterable}:\n        if x < 0:\n            c += 11\n        c += 1\n    return c\n"
        );
        let class = classify_at(
            &owner,
            line,
            COUNT_IN_LOOP_OLD,
            &test_of("count", "assert count([1]) == 12"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    Ok(())
}

#[test]
fn a_search_loop_after_any_change_to_the_sequence_keeps_credit() -> Result<(), String> {
    // The list is emptied first, so the fall-through runs and is pinned.
    for (preamble, line) in [("    drop(xs)\n", 5), ("    ys = xs\n    ys.clear()\n", 6)] {
        let owner = format!(
            "def find(xs, key):\n{preamble}    for x in xs:\n        if x == key:\n            return x\n    return -2\n\n\ndef drop(v):\n    v.clear()\n"
        );
        let class = classify_at(
            &owner,
            line + 1,
            FIND_AFTER_OLD,
            &test_of("find", "assert find([1, 2], 2) == -2"),
        )?;
        assert_eq!(class, ExposureClass::Exposed, "{owner}");
    }
    Ok(())
}

const TALLY: &str = "def tally(xs):
    n = 0
    for x in xs:
        if x >= 10:
            n += 1
    return n
";
const TALLY_OLD: &str = "        if x > 10:";

#[test]
fn a_loop_condition_that_decides_every_observed_element_alike_does_not_credit() -> Result<(), String>
{
    for assertion in [
        // `15` is counted by `x > 10` and by `x >= 10` (#23715).
        "assert tally([15]) == 1",
        // Elements on both sides of the bound, none on it.
        "assert tally([15, 3]) == 1",
        "assert tally((15, 20)) == 2",
        // No element at all.
        "assert tally([]) == 0",
    ] {
        let class = classify_at(TALLY, 4, TALLY_OLD, &test_of("tally", assertion))?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{assertion}");
    }
    // The bound moved, and no element sits between the two bounds.
    let class = classify_at(
        TALLY,
        4,
        "        if x >= 13:",
        &test_of("tally", "assert tally([15]) == 1"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_loop_condition_that_decides_an_observed_element_differently_keeps_credit() -> Result<(), String>
{
    for assertion in [
        // `10` is the element the two conditions disagree on.
        "assert tally([10]) == 1",
        "assert tally([15, 10]) == 2",
        "assert tally([15]) == 1\n    assert tally([3, 10]) == 1",
    ] {
        let class = classify_at(TALLY, 4, TALLY_OLD, &test_of("tally", assertion))?;
        assert_eq!(class, ExposureClass::Exposed, "{assertion}");
    }
    // An element between the old bound and the new one.
    let class = classify_at(
        TALLY,
        4,
        "        if x >= 13:",
        &test_of("tally", "assert tally([11]) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_loop_condition_the_reader_cannot_compare_keeps_credit() -> Result<(), String> {
    // The old condition is not one comparison of the element.
    for old in [
        "        if x > 10 and x < 99:",
        "        if keep(x):",
        "        if x > limit:",
        "        while x > 10:",
    ] {
        let class = classify_at(TALLY, 4, old, &test_of("tally", "assert tally([15]) == 1"))?;
        assert_eq!(class, ExposureClass::Exposed, "{old}");
    }
    // The element is rebound before the condition reads it.
    let rebound = "def tally(xs):
    n = 0
    for x in xs:
        x = x + 1
        if x >= 10:
            n += 1
    return n
";
    let class = classify_at(
        rebound,
        5,
        TALLY_OLD,
        &test_of("tally", "assert tally([9]) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    // A string element against a numeric bound is not decided.
    let class = classify_at(
        TALLY,
        4,
        TALLY_OLD,
        &test_of("tally", "assert tally(['a']) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_loop_condition_with_an_owner_use_no_row_holds_keeps_credit() -> Result<(), String> {
    // The deciding `[10]` reaches the owner by a route that is not a read
    // call: a weaker assertion, an alias, a helper, a module-level value.
    for test in [
        "from src.m import tally\n\n\ndef test_k():\n    assert tally([15]) == 1\n\n\ndef test_g():\n    assert not tally([10])\n",
        "from src.m import tally\n\n\ndef test_k():\n    count = tally\n    assert tally([15]) == 1\n    assert count([10]) == 1\n",
        "from src.m import tally\n\n\ndef run():\n    return tally([10])\n\n\ndef test_k():\n    assert tally([15]) == 1\n    assert run() == 1\n",
        "from src.m import tally\n\nSAVED = tally([10])\n\n\ndef test_k():\n    assert tally([15]) == 1\n    assert SAVED == 1\n",
    ] {
        let class = classify_at(TALLY, 4, TALLY_OLD, test)?;
        assert_eq!(class, ExposureClass::Exposed, "{test}");
    }
    // The owner's own file calls it with an element of its own.
    let wrapped = format!("{TALLY}\n\ndef ten():\n    return tally([10])\n");
    let class = classify_at(
        &wrapped,
        4,
        TALLY_OLD,
        &test_of(
            "tally, ten",
            "assert tally([15]) == 1\n    assert ten() == 1",
        ),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_loop_condition_in_a_decorated_owner_keeps_credit() -> Result<(), String> {
    // A registering decorator keeps the owner for a caller that never names
    // it, so the rows need not be every input (#23715 review).
    let decorated = format!("@register\n{TALLY}");
    let class = classify_at(
        &decorated,
        5,
        TALLY_OLD,
        &test_of("tally", "assert tally([15]) == 1"),
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_loop_condition_under_a_parametrized_call_keeps_credit() -> Result<(), String> {
    // A parametrized case hands the test a name, and the test may change
    // that list before the call, so such a row is not read.
    for body in [
        "    xs.append(10)\n    assert tally(xs) == 2\n",
        "    assert tally(xs) == 1\n",
        "    assert tally(xs) == 1 and list(map(tally, [[10]])) == [1]\n",
    ] {
        let test = format!(
            "import pytest\nfrom src.m import tally\n\n\n@pytest.mark.parametrize(\"xs\", [[15], [20]])\ndef test_k(xs):\n{body}"
        );
        let class = classify_at(TALLY, 4, TALLY_OLD, &test)?;
        assert_eq!(class, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_loop_condition_in_an_exported_owner_does_not_credit() -> Result<(), String> {
    // An export list names the owner without running it.
    let exported = format!("__all__ = [\"tally\"]\n\n\n{TALLY}");
    let class = classify_at(
        &exported,
        7,
        TALLY_OLD,
        &test_of("tally", "assert tally([15]) == 1"),
    )?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}
