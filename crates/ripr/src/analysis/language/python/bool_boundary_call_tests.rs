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

// Computed and `len()` inputs (#17344, second trigger: kjd/idna
// `valid_label_length` and `valid_contexto`).

const LEN_SOURCE: &str = "def valid_len(label: str) -> bool:\n    \"\"\"Whether the label fits.\"\"\"\n    return len(label) <= 64\n";

fn classify_source(
    source: &str,
    line: usize,
    new: &str,
    old: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/pkg/m.py"), source);
    let tests = extract_tests(Path::new("tests/test_m.py"), test_source);
    classify_change_with_source(
        Path::new("src/pkg/m.py"),
        line,
        new,
        Some(old),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "a boundary change should classify".to_string())
}

fn classify_len(test_source: &str) -> Result<Finding, String> {
    classify_source(
        LEN_SOURCE,
        3,
        "    return len(label) <= 64",
        "    return len(label) <= 63",
        test_source,
    )
}

fn assert_keeps_card(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    for prefix in [
        "uncredited_bool_boundary_call: ",
        "unread_bool_boundary_call: ",
    ] {
        assert!(!has_evidence(finding, prefix), "{:?}", finding.evidence);
    }
    assert!(
        has_evidence(finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
}

#[test]
fn repeated_string_len_input_on_the_split_withholds_the_repair_target() -> Result<(), String> {
    // `len("a" * 64)` is 64: `<= 63` rejects it, `<= 64` accepts it.
    let finding = classify_len(
        "from unittest import TestCase\nfrom pkg.m import valid_len\n\n\nclass T(TestCase):\n    def test_valid_len(self):\n        self.assertTrue(valid_len(\"a\" * 63))\n        self.assertFalse(valid_len(\"a\" * 64))\n",
    )?;
    assert_withheld(&finding, "self.assertFalse(valid_len(\"a\" * 64))");
    Ok(())
}

#[test]
fn computed_argument_the_comparison_reads_withholds_the_repair_target() -> Result<(), String> {
    let finding = classify_len(
        "from pkg.m import valid_len\n\n\ndef make_label(size):\n    return \"a\" * size\n\n\ndef test_valid_len():\n    assert valid_len(make_label(63))\n    assert not valid_len(make_label(64))\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding.evidence.iter().any(|line| {
            line.starts_with("unread_bool_boundary_call: ")
                && line.contains("assert valid_len(make_label(63))")
        }),
        "{:?}",
        finding.evidence
    );
    assert!(
        !has_evidence(&finding, "suggested_test_file: "),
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
            .first()
            .is_some_and(|entry| entry.contains("computed `label`")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn readable_len_inputs_off_the_boundary_keep_the_repair_target() -> Result<(), String> {
    // Positive control: lengths 10 and 100 read the same under both bounds.
    let finding = classify_len(
        "from pkg.m import valid_len\n\n\ndef test_valid_len():\n    assert valid_len(\"a\" * 10)\n    assert not valid_len(\"a\" * 100)\n",
    )?;
    assert_keeps_card(&finding);
    Ok(())
}

#[test]
fn computed_argument_without_a_truthiness_assertion_keeps_the_repair_target() -> Result<(), String>
{
    // `is not None` is not a truthiness check of the result, so the
    // computed argument is not read and the card stays.
    let finding = classify_len(
        "from pkg.m import valid_len\n\n\ndef make_label(size):\n    return \"a\" * size\n\n\ndef test_valid_len():\n    assert valid_len(make_label(64)) is not None\n",
    )?;
    assert_keeps_card(&finding);
    Ok(())
}

const CONTEXT_SOURCE: &str = "def ctx(label: str, pos: int) -> bool:\n    \"\"\"Check one codepoint.\n\n    :param pos: Index of the codepoint within ``label``.\n    \"\"\"\n    if pos > 1:\n        return label[pos - 1] == \"a\"\n    for ch in label:\n        if ch == \"b\":\n            return True\n    return False\n";

fn classify_context(test_source: &str) -> Result<Finding, String> {
    classify_source(
        CONTEXT_SOURCE,
        6,
        "    if pos > 1:",
        "    if pos > 0:",
        test_source,
    )
}

#[test]
fn docstring_param_line_does_not_hide_a_split_literal_input() -> Result<(), String> {
    // The idna `valid_contexto` shape: `label` is computed, but the changed
    // comparison reads only `pos`, bound to 1, which `pos > 0` accepts and
    // `pos > 1` rejects. The `:param pos:` docstring line and the loop do
    // not make `pos` unreadable.
    let finding = classify_context(
        "from unittest import TestCase\nfrom pkg.m import ctx\n\n\nclass T(TestCase):\n    def test_ctx(self):\n        a = \"a\"\n        g = \"g\"\n        self.assertTrue(ctx(a + g, 1))\n",
    )?;
    assert_withheld(&finding, "self.assertTrue(ctx(a + g, 1))");
    Ok(())
}

#[test]
fn computed_argument_the_comparison_does_not_read_keeps_the_repair_target() -> Result<(), String> {
    // `label` is computed but the changed comparison reads only `pos`,
    // bound to 5 on both sides of the edit: nothing splits and nothing the
    // comparison reads is unreadable.
    let finding = classify_context(
        "from unittest import TestCase\nfrom pkg.m import ctx\n\n\nclass T(TestCase):\n    def test_ctx(self):\n        a = \"a\"\n        g = \"g\"\n        self.assertTrue(ctx(a + g, 5))\n",
    )?;
    assert_keeps_card(&finding);
    Ok(())
}
