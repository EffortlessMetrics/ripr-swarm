#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::assertion_selection::PythonAssertionFocus;
use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::probe_shape::classify_probe_shape;
use super::super::related_tests::related_test_candidates;
use super::guard_raise_match::python_guard_raise_match_gap;
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const FEE_SOURCE: &str = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n";

fn classify_fee(old: &str, new: &str, tests: &str) -> Result<Finding, String> {
    let file = Path::new("fee.py");
    let source = FEE_SOURCE.replace(new, old);
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    classify_change_with_source(file, 2, new, Some(old), &owners, &tests, Some(&source))
        .ok_or_else(|| "fee guard change must classify".to_string())
}

#[test]
fn match_that_fits_both_arm_messages_is_weakly_exposed_on_a_boundary_edit() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|missing| missing.value.contains("n == 10")),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn distinguishing_match_stays_exposed_on_a_boundary_edit() -> Result<(), String> {
    for pattern in ["bad big", "bad small", "bad b"] {
        let tests = format!(
            "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='{pattern}'):\n        fee(10)\n"
        );
        let finding = classify_fee("    if n < 10:", "    if n <= 10:", &tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{pattern}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn distinct_exception_types_stay_exposed() -> Result<(), String> {
    let source = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise TypeError('bad big')\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "mixed types must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unittest_assertraisesregex_honest_twins() -> Result<(), String> {
    let shared = "import unittest\nfrom fee import fee\n\nclass T(unittest.TestCase):\n    def test_ten(self):\n        with self.assertRaisesRegex(ValueError, 'bad'):\n            fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", shared)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);

    let distinct = shared.replace("'bad'", "'bad big'");
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", &distinct)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn match_that_pins_the_old_outcome_stays_exposed_when_the_other_arm_is_a_call() -> Result<(), String>
{
    let source = "def check(n):\n    raise ValueError('bad big')\n\n\ndef fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    return check(n)\n";
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n";
    let owners = extract_owners(Path::new("fee.py"), source);
    let tests = extract_tests(Path::new("tests/test_fee.py"), tests);
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        6,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "callee arm must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn distinguishing_assertion_wins_over_fail_closed_patterns_in_any_order() -> Result<(), String> {
    let regex_first = "import pytest\nfrom fee import fee\n\ndef test_anchor():\n    with pytest.raises(ValueError, match='^bad'):\n        fee(10)\n\ndef test_pin():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n";
    let pin_first = "import pytest\nfrom fee import fee\n\ndef test_pin():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n\ndef test_anchor():\n    with pytest.raises(ValueError, match='^bad'):\n        fee(10)\n";
    for tests in [regex_first, pin_first] {
        let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "order-sensitive gap: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn non_literal_pattern_fails_closed() -> Result<(), String> {
    let tests = "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad (small|big)'):\n        fee(10)\n";
    let finding = classify_fee("    if n < 10:", "    if n <= 10:", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn chained_range_boundary_honest_twins() -> Result<(), String> {
    let new_source = "def fee(n):\n    if 0 <= n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n";
    let owners = extract_owners(Path::new("fee.py"), new_source);
    let shared = extract_tests(
        Path::new("tests/test_fee.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        fee(10)\n",
    );
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if 0 <= n <= 10:",
        Some("    if 0 <= n < 10:"),
        &owners,
        &shared,
        Some(new_source),
    )
    .ok_or_else(|| "chained guard must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");

    let distinct = extract_tests(
        Path::new("tests/test_fee.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad big'):\n        fee(10)\n",
    );
    let finding = classify_change_with_source(
        Path::new("fee.py"),
        2,
        "    if 0 <= n <= 10:",
        Some("    if 0 <= n < 10:"),
        &owners,
        &distinct,
        Some(new_source),
    )
    .ok_or_else(|| "chained guard must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unknown_false_arm_with_a_shared_match_fails_closed() -> Result<(), String> {
    let source = "def check(n):\n    raise ValueError('value too big')\n\n\ndef fee(n):\n    if n <= 10:\n        raise ValueError('value too small')\n    return check(n)\n";
    let owner = extract_owners(Path::new("fee.py"), source)
        .into_iter()
        .find(|owner| owner.name == "fee")
        .ok_or_else(|| "fee owner".to_string())?;
    let tests = extract_tests(
        Path::new("tests/test_fee.py"),
        "import pytest\nfrom fee import fee\n\ndef test_ten():\n    with pytest.raises(ValueError, match='value too'):\n        fee(10)\n",
    );
    let candidates = related_test_candidates(&owner, &tests);
    let new = "    if n <= 10:";
    let old = "    if n < 10:";
    let focus = PythonAssertionFocus::for_change(classify_probe_shape(new).0, new, Some(old));
    if python_guard_raise_match_gap(
        &owner,
        Some(source),
        6,
        new,
        Some("n == 10"),
        &candidates,
        &focus,
    )
    .is_none()
    {
        return Err("dynamic false arm with a shared match must gap".to_string());
    }
    Ok(())
}

#[test]
fn pass_through_caller_keeps_the_reading() -> Result<(), String> {
    let new_source = "def fee(n):\n    if n <= 10:\n        raise ValueError('bad small')\n    raise ValueError('bad big')\n\n\ndef run(n):\n    return fee(n)\n";
    let owners = extract_owners(Path::new("subject.py"), new_source);
    let tests = extract_tests(
        Path::new("tests/test_subject.py"),
        "import pytest\nfrom subject import run\n\ndef test_ten():\n    with pytest.raises(ValueError, match='bad'):\n        run(10)\n",
    );
    let finding = classify_change_with_source(
        Path::new("subject.py"),
        2,
        "    if n <= 10:",
        Some("    if n < 10:"),
        &owners,
        &tests,
        Some(new_source),
    )
    .ok_or_else(|| "forwarder must classify".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}
