#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Earlier guards on another parameter and range chains (#22370).

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{Binding, CallRow, after_guards};
use crate::domain::ExposureClass;
use std::path::Path;

fn row(line: usize, bindings: &[(&str, &str)]) -> CallRow {
    CallRow {
        expansion: None,
        file: Path::new("tests/test_demo.py").to_path_buf(),
        line,
        text: "f(..)".to_string(),
        elements: Default::default(),
        dict_keys: Default::default(),
        lengths: Default::default(),
        call_start: None,
        bindings: bindings
            .iter()
            .map(|(name, value)| {
                (
                    (*name).to_string(),
                    Binding {
                        value: (*value).to_string(),
                        from_default: false,
                    },
                )
            })
            .collect(),
    }
}

fn classify(
    source: &str,
    tests: &str,
    line: usize,
    before: &str,
    after: &str,
) -> Result<crate::domain::Finding, String> {
    let file = Path::new("demo.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_demo.py"), tests);
    classify_change_with_source(
        file,
        line,
        after,
        Some(before),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "expected a finding".to_string())
}

const HASHLIB_PREFIX: &str =
    "import hashlib\n\ndef f(n, enabled):\n    hashlib.md5(b'x').hexdigest()\n";

const HASHLIB_THREE_ARG: &str =
    "import hashlib\n\ndef f(n, flag, enabled):\n    hashlib.md5(b'x').hexdigest()\n";

#[test]
fn truthy_guard_on_another_parameter_sends_boundary_call_away() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        return 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let tests = "def test_guarded():\n    assert f(10, True) == 0\n\ndef test_in():\n    assert f(5, False) == 'in'\n";
    let finding = classify(&source, tests, 7, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn none_guard_on_another_parameter_sends_boundary_call_away() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled is None:\n        return 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let tests = "def test_guarded():\n    assert f(10, None) == 0\n\ndef test_in():\n    assert f(5, False) == 'in'\n";
    let finding = classify(&source, tests, 7, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn chained_range_after_guard_on_another_parameter_is_weakly_exposed() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        return 0\n    if 0 <= n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let tests = "def test_guarded():\n    assert f(10, True) == 0\n\ndef test_in():\n    assert f(5, False) == 'in'\n";
    let finding = classify(
        &source,
        tests,
        7,
        "    if 0 <= n < 10:",
        "    if 0 <= n <= 10:",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn inserting_guard_while_widening_comparison_is_weakly_exposed() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        return 0\n    if n <= 10:\n        return 'in'\n    return 'out'\n"
    );
    let guarded = "from demo import f\n\ndef test_guarded():\n    assert f(10, True) == 0\n\ndef test_in():\n    assert f(5, False) == 'in'\n";
    let finding = classify(&source, guarded, 7, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    let passing = "from demo import f\n\ndef test_boundary():\n    assert f(10, False) == 'in'\n\ndef test_in():\n    assert f(5, False) == 'in'\n";
    let finding = classify(&source, passing, 7, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn non_exiting_guard_does_not_skip_a_later_exiting_guard() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_THREE_ARG}    if flag:\n        _ = 0\n    if enabled:\n        return 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let tests = "from demo import f\n\ndef test_sent_away():\n    assert f(10, True, True) == 0\n";
    let finding = classify(&source, tests, 9, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn call_that_passes_another_parameters_guard_stays_exposed() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        return 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let tests = "from demo import f\n\ndef test_boundary():\n    assert f(10, False) == 'in'\n\ndef test_in():\n    assert f(5, False) == 'in'\n";
    let finding = classify(&source, tests, 7, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn non_exiting_guard_still_lets_boundary_call_through() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        _ = 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let tests = "from demo import f\n\ndef test_boundary():\n    assert f(10, True) == 'in'\n";
    let finding = classify(&source, tests, 7, "    if n < 10:", "    if n <= 10:")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn split_places_guarded_boundary_row_in_unreached() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        return 0\n    if n <= 10:\n        return 'in'\n    return 'out'\n"
    );
    let file = Path::new("demo.py");
    let owner = extract_owners(file, &source)
        .into_iter()
        .find(|owner| owner.name == "f")
        .ok_or("f")?;
    let rows = [
        row(1, &[("n", "10"), ("enabled", "True")]),
        row(2, &[("n", "5"), ("enabled", "False")]),
    ];
    let reach = after_guards::split(
        ("    if n <= 10:", Some("    if n < 10:")),
        ("n", "10"),
        &owner,
        &source,
        &rows,
        &[],
        &[],
    )
    .ok_or("split")?;
    assert!(reach.unreached.iter().any(|row| {
        row.bindings
            .get("enabled")
            .is_some_and(|binding| binding.value == "True")
    }));
    assert!(reach.reaching.iter().all(|row| {
        row.bindings
            .get("n")
            .is_some_and(|binding| binding.value != "10")
    }));
    Ok(())
}

#[test]
fn rows_after_earlier_guards_drop_sent_away_calls() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled:\n        return 0\n    if 0 <= n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let file = Path::new("demo.py");
    let owner = extract_owners(file, &source)
        .into_iter()
        .find(|owner| owner.name == "f")
        .ok_or("f")?;
    let rows = [
        row(1, &[("n", "10"), ("enabled", "True")]),
        row(2, &[("n", "5"), ("enabled", "False")]),
    ];
    let kept = after_guards::rows_after_earlier_guards(
        "    if 0 <= n <= 10:",
        &owner,
        &source.replace("if 0 <= n < 10:", "if 0 <= n <= 10:"),
        &rows,
        &[],
    )
    .ok_or("filter")?;
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].bindings.get("n").map(|b| b.value.as_str()),
        Some("5")
    );
    Ok(())
}

#[test]
fn syntactic_call_without_import_counts_as_free_function_identity() {
    let source = format!("{HASHLIB_PREFIX}    if n < 10:\n        return 'in'\n    return 'out'\n");
    let owner = extract_owners(Path::new("demo.py"), &source)
        .into_iter()
        .find(|o| o.name == "f")
        .expect("f");
    let tests = extract_tests(
        Path::new("tests/test_demo.py"),
        "def test_in():\n    assert f(10, \"ab\") == 'in'\n",
    );
    let test = &tests[0];
    let assertion = "assert f(10, \"ab\") == 'in'";
    assert!(
        super::super::related_tests::strong_test_calls_free_function_owner(test, &owner, assertion),
        "relation={:?}",
        super::super::related_tests::related_test_relation(test, &owner)
    );
}

#[test]
fn unreadable_guard_on_another_parameter_keeps_exposed() -> Result<(), String> {
    let cases: &[(&str, &str)] = &[
        (
            "enabled.startswith(\"x\")",
            "def test_in():\n    assert f(10, \"ab\") == 'in'\n",
        ),
        (
            "enabled in (\"x\", \"y\")",
            "def test_in():\n    assert f(10, \"ab\") == 'in'\n",
        ),
        (
            "len(enabled) == 0",
            "def test_in():\n    assert f(10, \"ab\") == 'in'\n",
        ),
        (
            "enabled.get(\"x\")",
            "def test_in():\n    assert f(10, {}) == 'in'\n",
        ),
        (
            "n % 7 == 0",
            "def test_in():\n    assert f(10, False) == 'in'\n",
        ),
        (
            "not isinstance(n, int)",
            "def test_in():\n    assert f(10, False) == 'in'\n",
        ),
    ];
    for (guard, tests) in cases {
        let source = format!(
            "{HASHLIB_PREFIX}    if {guard}:\n        return 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
        );
        let finding = classify(&source, tests, 7, "    if n < 10:", "    if n <= 10:")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "guard `{guard}` should not demote credit when static analysis cannot show the arm"
        );
    }
    Ok(())
}

#[test]
fn rows_after_unreadable_guard_keeps_every_call_row() -> Result<(), String> {
    let source = format!(
        "{HASHLIB_PREFIX}    if enabled.startswith(\"x\"):\n        return 0\n    if n < 10:\n        return 'in'\n    return 'out'\n"
    );
    let owner = extract_owners(Path::new("demo.py"), &source)
        .into_iter()
        .find(|o| o.name == "f")
        .ok_or("f")?;
    let rows = [
        row(1, &[("n", "10"), ("enabled", "\"ab\"")]),
        row(2, &[("n", "5"), ("enabled", "False")]),
    ];
    let kept =
        after_guards::rows_after_earlier_guards("    if n < 10:", &owner, &source, &rows, &[])
            .ok_or("filter")?;
    assert_eq!(kept.len(), rows.len());
    Ok(())
}
