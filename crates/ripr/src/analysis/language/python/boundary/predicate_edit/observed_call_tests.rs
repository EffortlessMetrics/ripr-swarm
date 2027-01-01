#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A condition that became a comparison (#23015). Every row was compared with
//! real pytest: a credited test fails on one side only.

use crate::analysis::language::python::call_chain_tests::classify;
use crate::domain::{ExposureClass, Finding};

type Check = Result<(), String>;

/// The class of `if <old>:` -> `if <new>:` in a function whose loop RIPR does
/// not follow, under a test that checks each `(argument, result)`.
fn class_of(old: &str, new: &str, checks: &[(&str, &str)]) -> Result<ExposureClass, String> {
    Ok(finding_of(old, new, checks, &[])?.class)
}

fn finding_of(
    old: &str,
    new: &str,
    checks: &[(&str, &str)],
    others: &[(&str, &str)],
) -> Result<Finding, String> {
    let line = |condition: &str| format!("    if {condition}:");
    let source = format!(
        "def pad(text, total):\n{}\n        return \"\"\n    while True:\n        if len(text) <= total:\n            return text\n        text = text[:-1]\n",
        line(new)
    );
    let mut test = "from app.cells import pad\n\n\ndef test_pad():\n".to_string();
    // `"f"` is a string, not the start of an f-string.
    test.push_str("    assert pad(\"f\", 0) == \"\"\n");
    for (total, result) in checks {
        test.push_str(&format!(
            "    assert pad(\"foo\", {total}) == \"{result}\"\n"
        ));
    }
    let mut files = vec![
        ("app/__init__.py", ""),
        ("app/cells.py", source.as_str()),
        ("tests/test_cells.py", test.as_str()),
    ];
    files.extend_from_slice(others);
    classify(&files, "app/cells.py", 2, &line(old), &line(new))
}

#[test]
fn a_call_on_the_new_bound_that_took_the_same_branch_before_is_no_witness() -> Check {
    for (old, new) in [
        ("not total", "total <= 0"),
        ("not total", "total < 1"),
        ("total is None or not total", "total <= 0"),
    ] {
        let class = class_of(old, new, &[("0", ""), ("2", "fo")])?;
        assert_ne!(class, ExposureClass::Exposed, "{old} -> {new}");
    }
    Ok(())
}

#[test]
fn a_call_that_the_edit_turns_keeps_its_credit() -> Check {
    for (old, new, checks) in [
        ("total is None", "total <= 0", [("0", ""), ("2", "fo")]),
        ("not total", "total <= 2", [("2", ""), ("3", "foo")]),
        ("total < 0", "total <= 0", [("0", ""), ("2", "fo")]),
    ] {
        let class = class_of(old, new, &checks)?;
        assert_eq!(class, ExposureClass::Exposed, "{old} -> {new}");
    }
    Ok(())
}

/// rich `dbb27d30`: another module runs the function too, so its tests may pass
/// other values. The credit goes and no missing input is named.
#[test]
fn a_function_other_code_also_runs_loses_the_credit_without_a_named_input() -> Check {
    let others = [
        (
            "app/rule.py",
            "from app.cells import pad\n\n\ndef rule(width):\n    return pad(\"foo\", width - 1)\n",
        ),
        (
            "tests/test_rule.py",
            "from app.cells import pad\nfrom app.rule import rule\n\n\ndef test_rule():\n    assert rule(3) == \"fo\"\n\n\ndef test_many():\n    for size in range(3):\n        assert (len(pad(\"foo\", size)) == size)\n",
        ),
    ];
    let checks = [("0", ""), ("2", "fo")];
    let finding = finding_of("not total", "total <= 0", &checks, &others)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding.activation.missing_discriminators.is_empty(),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

/// A guard that raises, above a loop: one call sees the exception, another
/// the returned count. A name the loop binds is no call value any more.
#[test]
fn a_raising_guard_above_a_for_loop_is_read_too() -> Check {
    let class_of = |head: &str, target: &str| -> Result<ExposureClass, String> {
        let source = format!(
            "def count(items, n):\n{head}    if n <= 0:\n        raise ValueError(n)\n    total = 0\n    for {target} in items:\n        total += 1\n    return total\n"
        );
        let test = "import pytest\nfrom app.cells import count\n\n\ndef test_count():\n    with pytest.raises(ValueError):\n        count(\"foo\", 0)\n    assert count(\"foo\", 2) == 3\n";
        let finding = classify(
            &[
                ("app/__init__.py", ""),
                ("app/cells.py", source.as_str()),
                ("tests/test_cells.py", test),
            ],
            "app/cells.py",
            2 + head.lines().count(),
            "    if not n:",
            "    if n <= 0:",
        )?;
        Ok(finding.class)
    };
    assert_eq!(class_of("", "item")?, ExposureClass::WeaklyExposed);
    // `n - 1` is negative for the first call, so the edit turns it.
    for head in ["    n = n - 1\n", "    (n := n - 1)\n"] {
        assert_eq!(class_of(head, "item")?, ExposureClass::Exposed, "{head}");
    }
    Ok(())
}
