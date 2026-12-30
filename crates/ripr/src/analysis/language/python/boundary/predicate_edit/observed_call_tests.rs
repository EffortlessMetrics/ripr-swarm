#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A condition that became a comparison (#23015). Every row was compared with
//! real pytest: a credited test fails on one side only.

use crate::analysis::language::python::call_chain_tests::classify;
use crate::domain::ExposureClass;

type Check = Result<(), String>;

/// The class of `if <old>:` -> `if <new>:` in a function whose loop RIPR does
/// not follow, under a test that checks each `(argument, result)`.
fn class_of(old: &str, new: &str, checks: &[(&str, &str)]) -> Result<ExposureClass, String> {
    let line = |condition: &str| format!("    if {condition}:");
    let source = format!(
        "def pad(text, total):\n{}\n        return \"\"\n    while True:\n        if len(text) <= total:\n            return text\n        text = text[:-1]\n",
        line(new)
    );
    let mut test = "from app.cells import pad\n\n\ndef test_pad():\n".to_string();
    for (total, result) in checks {
        test.push_str(&format!(
            "    assert pad(\"foo\", {total}) == \"{result}\"\n"
        ));
    }
    let finding = classify(
        &[
            ("app/__init__.py", ""),
            ("app/cells.py", source.as_str()),
            ("tests/test_cells.py", test.as_str()),
        ],
        "app/cells.py",
        2,
        &line(old),
        &line(new),
    )?;
    Ok(finding.class)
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
