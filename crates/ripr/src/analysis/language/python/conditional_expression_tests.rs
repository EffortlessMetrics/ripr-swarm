#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for the unreached conditional-expression arm rule (#9184).
//!
//! Each shape that must stop crediting `exposed` has a control that keeps the
//! credit when an observed input evaluates the changed arm, and fail-open
//! probes for every shape the reader refuses.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/greet.py";
const TEST_FILE: &str = "tests/test_greet.py";
const IMPORT: &str = "from src.greet import cap, greet";

/// Classify the last line of `owner` against `test_body`.
fn classify(owner: &str, old_line: &str, test_body: &str) -> Result<ExposureClass, String> {
    finding(owner, old_line, test_body).map(|finding| finding.class)
}

/// Whether this rule (and not the boundary or oracle logic) produced the
/// verdict: its reason names the conditional-expression arm.
fn rule_fired(owner: &str, old_line: &str, test_body: &str) -> Result<bool, String> {
    finding(owner, old_line, test_body)
        .map(|finding| format!("{finding:?}").contains("arm of a conditional expression"))
}

fn finding(owner: &str, old_line: &str, test_body: &str) -> Result<Finding, String> {
    let line = owner.lines().count();
    let new_line = owner
        .lines()
        .last()
        .ok_or_else(|| "owner is empty".to_string())?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), &format!("{IMPORT}\n\n\n{test_body}"));
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(owner),
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

const TRUE_ARM: &str = "def greet(name, loud=False):\n    msg = \"hi \" + name\n    return msg.lower() if loud else msg";
const TRUE_ARM_OLD: &str = "    return msg.upper() if loud else msg";

#[test]
fn a_true_arm_no_observed_input_takes_does_not_credit() -> Result<(), String> {
    // The default `loud=False` and an explicit `False` never take the arm.
    let omitted = "def test_greet():\n    assert greet(\"a\") == \"hi a\"\n";
    assert_eq!(
        classify(TRUE_ARM, TRUE_ARM_OLD, omitted)?,
        ExposureClass::WeaklyExposed
    );
    let explicit = "def test_greet():\n    assert greet(\"a\", loud=False) == \"hi a\"\n    assert greet(\"b\", False) == \"hi b\"\n";
    assert_eq!(
        classify(TRUE_ARM, TRUE_ARM_OLD, explicit)?,
        ExposureClass::WeaklyExposed
    );
    // A single loud call evaluates the changed arm: the credit stays.
    let reached = "def test_greet():\n    assert greet(\"a\") == \"hi a\"\n    assert greet(\"a\", loud=True) == \"hi a\"\n";
    assert_eq!(
        classify(TRUE_ARM, TRUE_ARM_OLD, reached)?,
        ExposureClass::Exposed
    );
    // A truthy non-bool literal takes the arm as well.
    let truthy = "def test_greet():\n    assert greet(\"a\", 1) == \"hi a\"\n";
    assert_eq!(
        classify(TRUE_ARM, TRUE_ARM_OLD, truthy)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_false_arm_every_observed_input_skips_does_not_credit() -> Result<(), String> {
    let owner = "def greet(name, loud=False):\n    msg = \"hi \" + name\n    return msg.upper() if loud else msg + \"!\"";
    let old = "    return msg.upper() if loud else msg";
    let always_loud = "def test_greet():\n    assert greet(\"a\", loud=True) == \"HI A\"\n";
    assert_eq!(
        classify(owner, old, always_loud)?,
        ExposureClass::WeaklyExposed
    );
    let quiet_too = "def test_greet():\n    assert greet(\"a\", loud=True) == \"HI A\"\n    assert greet(\"a\") == \"hi a!\"\n";
    assert_eq!(classify(owner, old, quiet_too)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_comparison_condition_never_reads_exposed_when_the_arm_is_unreached() -> Result<(), String> {
    // Numeric thresholds are claimed first by the boundary reader, so this
    // pins the verdict (not which reader produced it): every input is below
    // the threshold, the changed true arm never runs, and no credit is given.
    let small = "def test_cap():\n    assert cap(1) == 1\n    assert cap(2) == 2\n";
    let owner = "def cap(n):\n    return n * 3 if n > 10 else n";
    let old = "    return n * 2 if n > 10 else n";
    assert_eq!(classify(owner, old, small)?, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_changed_arm_is_no_moved_limit() -> Result<(), String> {
    // The limit is the same on both versions, so no input on it is missing: a
    // call that takes the changed arm notices the edit, one that takes the
    // other arm does not (#23493).
    let old = "    return n * 2 if n > 3 else n";
    // Each row holds the calls with the answer of the new version.
    for (line, takes, skips) in [
        ("    return n * 3 if n > 3 else n", (4, 12), (2, 2)),
        (
            "    return n * 3 if n > 3 else n  # triple",
            (4, 12),
            (2, 2),
        ),
        ("    return n * 2 if n > 3 else n + 1", (2, 3), (4, 8)),
    ] {
        let owner = format!("def cap(n):\n{line}");
        let test =
            |(n, answer): (i32, i32)| format!("def test_cap():\n    assert cap({n}) == {answer}\n");
        assert_eq!(
            classify(&owner, old, &test(takes))?,
            ExposureClass::Exposed,
            "{line}"
        );
        let missed = finding(&owner, old, &test(skips))?;
        assert_eq!(missed.class, ExposureClass::WeaklyExposed, "{line}");
        assert!(
            !format!("{missed:?}").contains("n == 3"),
            "{line}: {missed:?}"
        );
    }
    // Only a call the exact assertion compares shows the arm: the test passes on
    // both versions while another call takes it.
    let owner = "def cap(n):\n    return n * 3 if n > 3 else 0";
    let old_zero = "    return n * 2 if n > 3 else 0";
    for (body, class) in [
        (
            "cap(5)\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert cap(2) == 0\n    cap(5)",
            ExposureClass::WeaklyExposed,
        ),
        ("cap(5); assert cap(2) == 0", ExposureClass::WeaklyExposed),
        (
            "assert cap(5) > 3\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert isinstance(cap(5), int)\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        // The assertion compares something made of the answer, the same on
        // both versions.
        (
            "assert cap(5) and cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert cap(5) % 5 == 0\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert len(str(cap(5))) == 2\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert bool(cap(5)) == True\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert cap(5) % 6 == 3\n    assert cap(2) == 0",
            ExposureClass::Exposed,
        ),
        // A loop is run item by item.
        (
            "for n, wanted in [(5, 3), (2, -1)]:\n        assert cap(n) > wanted",
            ExposureClass::WeaklyExposed,
        ),
        (
            "assert sorted([cap(5), 0])[0] == 0\n    assert cap(2) == 0",
            ExposureClass::WeaklyExposed,
        ),
        (
            "for n, wanted in [(5, 15), (2, 0)]:\n        assert cap(n) == wanted",
            ExposureClass::Exposed,
        ),
        (
            "assert cap(2) == 0\n    assert cap(5) == 15",
            ExposureClass::Exposed,
        ),
        (
            "got = cap(5)\n    assert cap(2) == 0\n    assert got == 15",
            ExposureClass::Exposed,
        ),
    ] {
        let test = format!("def test_cap():\n    {body}\n");
        assert_eq!(classify(owner, old_zero, &test)?, class, "{body}");
    }
    // A moved limit still asks for the input on it.
    let moved = finding(
        "def cap(n):\n    return n * 3 if n >= 3 else n",
        old,
        "def test_cap():\n    assert cap(4) == 12\n",
    )?;
    assert_eq!(moved.class, ExposureClass::WeaklyExposed);
    assert!(format!("{moved:?}").contains("n == 3"), "{moved:?}");
    Ok(())
}

/// The parameter, a condition no text rule reads, an input that meets it and
/// one that does not.
const CONDITIONS: [(&str, &str, &str, &str); 5] = [
    ("s", "len(s) > 3", "'abcd'", "'b'"),
    ("n", "n > 3 and n < 9", "5", "10"),
    ("n", "3 < n < 9", "5", "10"),
    ("o", "o['a'] > 3", "{'a': 5}", "{'a': 1}"),
    ("n", "n % 2 == 0", "4", "5"),
];

#[test]
fn a_test_run_on_both_versions_settles_any_condition() -> Result<(), String> {
    for (parameter, condition, meets, misses) in CONDITIONS {
        let owner = format!("def cap({parameter}):\n    return 3 if {condition} else 2");
        let old = format!("    return 1 if {condition} else 2");
        for (body, exposed) in [
            (format!("assert cap({meets}) == 3"), true),
            (format!("got = cap({meets})\n    assert got == 3"), true),
            (format!("assert cap({misses}) == 2"), false),
            (
                format!("cap({meets})\n    assert cap({misses}) == 2"),
                false,
            ),
        ] {
            let class = classify(&owner, &old, &format!("def test_cap():\n    {body}\n"))?;
            assert_eq!(class == ExposureClass::Exposed, exposed, "{owner}: {body}");
        }
    }
    Ok(())
}

/// The input that takes the changed value is of another kind than the one the
/// test passes.
#[test]
fn a_condition_on_the_kind_of_a_value_is_met_by_that_kind() -> Result<(), String> {
    for (condition, meets, misses) in [
        ("s is None", "None", "'c'"),
        ("s is not None", "'c'", "None"),
        ("isinstance(s, str)", "'a'", "4"),
        ("isinstance(s, list)", "[1]", "'a'"),
        ("isinstance(s, (int, float))", "4", "'a'"),
        ("not isinstance(s, str)", "4", "'a'"),
    ] {
        let owner = format!("def cap(s):\n    return 3 if {condition} else 2");
        let old = format!("    return 1 if {condition} else 2");
        for (body, exposed) in [
            (format!("assert cap({meets}) == 3"), true),
            (format!("assert cap({misses}) == 2"), false),
        ] {
            let class = classify(&owner, &old, &format!("def test_cap():\n    {body}\n"))?;
            assert_eq!(class == ExposureClass::Exposed, exposed, "{owner}: {body}");
        }
    }
    Ok(())
}

#[test]
fn a_negated_or_joined_condition_is_read_part_by_part() -> Result<(), String> {
    let old = "    return name if not loud else name.upper()";
    let owner = "def greet(name, loud=False):\n    return name if not loud else name.title()";
    let quiet = "def test_greet():\n    assert greet(\"a\") == \"a\"\n";
    let loud = "def test_greet():\n    assert greet(\"ab\", True) == \"Ab\"\n";
    assert_eq!(classify(owner, old, quiet)?, ExposureClass::WeaklyExposed);
    assert_eq!(classify(owner, old, loud)?, ExposureClass::Exposed);
    let old = "    return n * 2 if n > 3 and loud else n";
    let owner = "def cap(n, loud=False):\n    return n * 3 if n > 3 and loud else n";
    for (call, class) in [
        ("cap(4)", ExposureClass::WeaklyExposed),
        ("cap(2, True)", ExposureClass::WeaklyExposed),
        ("cap(4, True)", ExposureClass::Exposed),
    ] {
        let test = format!("def test_cap():\n    assert {call} == 12\n");
        assert_eq!(classify(owner, old, &test)?, class, "{call}");
    }
    Ok(())
}

#[test]
fn unreadable_shapes_fail_open() -> Result<(), String> {
    let omitted = "def test_greet():\n    assert greet(\"a\") == \"hi a\"\n";
    // The condition changed too: a predicate-boundary question, not this rule.
    let cond_changed = "def greet(name, loud=False):\n    msg = \"hi \" + name\n    return msg.lower() if not loud else msg";
    assert!(!rule_fired(cond_changed, TRUE_ARM_OLD, omitted)?);
    // The owner rebinds the condition parameter before the expression.
    let rebound = "def greet(name, loud=False):\n    loud = name == \"a\"\n    msg = \"hi \" + name\n    return msg.lower() if loud else msg";
    assert!(!rule_fired(rebound, TRUE_ARM_OLD, omitted)?);
    // A nested conditional expression is not read.
    let nested = "def greet(name, loud=False):\n    msg = \"hi \" + name\n    return msg.lower() if loud else msg if name else \"\"";
    assert!(!rule_fired(nested, TRUE_ARM_OLD, omitted)?);
    // A non-literal argument leaves the row unreadable.
    let dynamic = "def test_greet(flag):\n    assert greet(\"a\", loud=flag) == \"hi a\"\n";
    assert!(!rule_fired(TRUE_ARM, TRUE_ARM_OLD, dynamic)?);
    Ok(())
}

#[test]
fn a_rebound_default_parameter_is_not_credited_as_truthiness_discriminated() -> Result<(), String> {
    // The omitted `loud` takes its `False` default, but the owner rebinds the
    // name through a statement form that is not an assignment, so the call's
    // default no longer predicts what the expression reads.
    let omitted = "def test_greet():\n    assert greet(\"a\") == \"hi a\"\n";
    for rebinding in [
        "    import settings as loud",
        "    from settings import loud",
        "    def loud():\n        return True",
        "    class loud:\n        pass",
        "    del loud",
        "    global loud",
    ] {
        let owner = format!(
            "def greet(name, loud=False):\n{rebinding}\n    msg = \"hi \" + name\n    return msg.lower() if loud else msg"
        );
        assert!(
            !rule_fired(&owner, TRUE_ARM_OLD, omitted)?,
            "rebinding `{rebinding}` must fail open"
        );
    }
    // Discriminating control: a body that never binds `loud` keeps the
    // unreached-arm downgrade for the very same omitted default.
    let untouched = "def greet(name, loud=False):\n    import settings\n    msg = \"hi \" + name\n    return msg.lower() if loud else msg";
    assert_eq!(
        classify(untouched, TRUE_ARM_OLD, omitted)?,
        ExposureClass::WeaklyExposed
    );
    // A same-prefixed name is a different binding and must not over-refuse.
    let sibling = "def greet(name, loud=False):\n    import settings as loudness\n    msg = \"hi \" + name\n    return msg.lower() if loud else msg";
    assert_eq!(
        classify(sibling, TRUE_ARM_OLD, omitted)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
