//! Tests for the uncredited truthiness boundary call (#17344): a related test
//! that already calls the owner with an input the changed comparison treats
//! differently, under `assertTrue`/`assertFalse`/`assert`/`assert not` on a
//! non-bool owner, withholds the repair target without crediting the assertion.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const SOURCE: &str = "def at_least(iterable, n):\n    items = list(iterable)\n    if n < 2:\n        return False\n    return len(items) >= n\n";

fn classify(test_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/pkg/m.py"), SOURCE);
    let tests = extract_tests(Path::new("tests/test_m.py"), test_source);
    classify_change_with_old(
        Path::new("src/pkg/m.py"),
        3,
        "    if n < 3:",
        Some("    if n < 2:"),
        &owners,
        &tests,
    )
    .ok_or_else(|| "a boundary change should classify".to_string())
}

fn has_evidence(finding: &Finding, prefix: &str) -> bool {
    finding.evidence.iter().any(|line| line.starts_with(prefix))
}

fn assert_withheld(finding: &Finding, assertion: &str) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding.evidence.iter().any(|line| {
            line.starts_with("uncredited_bool_boundary_call: ") && line.contains(assertion)
        }),
        "{:?}",
        finding.evidence
    );
    assert!(
        !has_evidence(finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
    assert!(
        !has_evidence(finding, "suggested_repair_action: "),
        "{:?}",
        finding.evidence
    );
    assert!(
        finding.activation.missing_discriminators.is_empty(),
        "{:?}",
        finding.activation.missing_discriminators
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("may already catch this change")),
        "{:?}",
        finding.missing
    );
}

const UNITTEST_HEADER: &str = "from unittest import TestCase\nfrom pkg.m import at_least\n\n\nclass AtLeastTests(TestCase):\n";

#[test]
fn unittest_assert_true_on_the_split_input_withholds_the_repair_target() -> Result<(), String> {
    let finding = classify(&format!(
        "{UNITTEST_HEADER}    def test_small(self):\n        self.assertFalse(at_least([], 1))\n\n    def test_boundary(self):\n        self.assertTrue(at_least([1, 2], 2))\n"
    ))?;
    assert_withheld(&finding, "self.assertTrue(at_least([1, 2], 2))");
    Ok(())
}

#[test]
fn unittest_assert_false_on_the_split_input_withholds_the_repair_target() -> Result<(), String> {
    let finding = classify(&format!(
        "{UNITTEST_HEADER}    def test_boundary(self):\n        self.assertFalse(at_least([], 2))\n"
    ))?;
    assert_withheld(&finding, "self.assertFalse(at_least([], 2))");
    Ok(())
}

#[test]
fn pytest_assert_not_on_the_split_input_withholds_the_repair_target() -> Result<(), String> {
    let finding = classify(
        "from pkg.m import at_least\n\n\ndef test_boundary():\n    assert not at_least([], 2)\n",
    )?;
    assert_withheld(&finding, "assert not at_least([], 2)");
    Ok(())
}

#[test]
fn off_boundary_truthiness_calls_keep_the_repair_target() -> Result<(), String> {
    // Positive control: 1 and 5 give `n < 2` and `n < 3` the same value, so
    // no call splits the edit and the repair target stays.
    let finding = classify(&format!(
        "{UNITTEST_HEADER}    def test_small(self):\n        self.assertFalse(at_least([], 1))\n\n    def test_large(self):\n        self.assertFalse(at_least([], 5))\n"
    ))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        !has_evidence(&finding, "uncredited_bool_boundary_call: "),
        "{:?}",
        finding.evidence
    );
    assert!(
        has_evidence(&finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
    assert!(
        !finding.activation.missing_discriminators.is_empty(),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn split_input_under_a_non_truthiness_smoke_keeps_the_repair_target() -> Result<(), String> {
    // `is not None` is not a truthiness check of the result: the rule does
    // not read it, so the existing repair signal is unchanged.
    let finding = classify(
        "from pkg.m import at_least\n\n\ndef test_boundary():\n    assert at_least([], 2) is not None\n",
    )?;
    assert!(
        !has_evidence(&finding, "uncredited_bool_boundary_call: "),
        "{:?}",
        finding.evidence
    );
    Ok(())
}
