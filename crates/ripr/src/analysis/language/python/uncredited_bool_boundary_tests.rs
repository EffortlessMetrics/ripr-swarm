//! Tests for withholding a repair when an uncredited truthiness assertion
//! already calls the owner on the changed boundary (#17344).

use super::owners_tests::{extract_owners, extract_tests};
use super::uncredited_bool_boundary::truthiness_call_on;
use super::*;

const OWNER: &str = "src/pkg/m.py";
/// `more_itertools.exactly_n`, reduced: not provably bool-returning, so a
/// truthiness assertion on it stays smoke (#13620).
const SOURCE: &str = "def exactly_n(iterable, n, predicate=bool):\n    iterator = filter(predicate, iterable)\n    if n <= 0:\n        if n < 0:\n            return False\n        for _ in iterator:\n            return False\n        return True\n    return sum(1 for _ in iterator) == n\n";

fn classify(test_path: &str, test_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new(OWNER), SOURCE);
    classify_with_owners(test_path, test_source, &owners)
}

fn classify_with_owners(
    test_path: &str,
    test_source: &str,
    owners: &[PythonOwner],
) -> Result<Finding, String> {
    let tests = extract_tests(Path::new(test_path), test_source);
    classify_change_with_old(
        Path::new(OWNER),
        4,
        "        if n < -1:",
        Some("        if n < 0:"),
        owners,
        &tests,
    )
    .ok_or_else(|| "the changed predicate should classify".to_string())
}

fn has_evidence(finding: &Finding, prefix: &str) -> bool {
    finding.evidence.iter().any(|line| line.starts_with(prefix))
}

const UNITTEST_AT_BOUNDARY: &str = "from unittest import TestCase\nfrom pkg.m import exactly_n\n\n\nclass ExactlyNTests(TestCase):\n    def test_false(self):\n        self.assertFalse(exactly_n([True], -1))\n        self.assertFalse(exactly_n([], -1))\n\n    def test_empty(self):\n        self.assertTrue(exactly_n([], 0))\n        self.assertFalse(exactly_n([], 1))\n";

#[test]
fn unittest_assert_false_on_the_boundary_withholds_the_repair() -> Result<(), String> {
    let finding = classify("tests/test_m.py", UNITTEST_AT_BOUNDARY)?;

    // The assertion is still not credited as a pin.
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    // No repair target and no missing discriminator: the suite may already
    // catch the edit.
    assert!(
        !has_evidence(&finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
    assert!(!has_evidence(&finding, "missing_discriminator: "));
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding.evidence.iter().any(|line| line
            == "uncredited_boundary_assertion: self.assertFalse(exactly_n([True], -1)) (test_false)"),
        "{:?}",
        finding.evidence
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line
                .contains("`test_false` already calls `exactly_n` on the changed boundary")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn unittest_assert_false_off_the_boundary_keeps_the_repair() -> Result<(), String> {
    // Positive control: the same assertions at -5 take the `n < 0` and the
    // `n < -1` branch alike, so nothing in the suite discriminates the edit.
    let finding = classify(
        "tests/test_m.py",
        &UNITTEST_AT_BOUNDARY.replace(", -1)", ", -5)"),
    )?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        has_evidence(&finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
    assert!(has_evidence(&finding, "missing_discriminator: "));
    assert!(!has_evidence(&finding, "uncredited_boundary_assertion: "));
    Ok(())
}

#[test]
fn a_class_whose_asserts_may_be_replaced_keeps_the_repair() -> Result<(), String> {
    // #17880: handing the class on as a value lets a helper install a lenient
    // `assertFalse`, so the on-boundary call is no evidence the suite catches
    // the edit. The card must stay.
    let finding = classify(
        "tests/test_m.py",
        &format!("{UNITTEST_AT_BOUNDARY}\n\nsoften(ExactlyNTests)\n"),
    )?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(!has_evidence(&finding, "uncredited_boundary_assertion: "));
    assert!(
        has_evidence(&finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn pytest_assert_not_on_the_boundary_withholds_the_repair() -> Result<(), String> {
    let finding = classify(
        "tests/test_m.py",
        "from pkg.m import exactly_n\n\n\ndef test_false():\n    assert not exactly_n([], -1)\n\n\ndef test_empty():\n    assert exactly_n([], 0)\n",
    )?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(!has_evidence(&finding, "suggested_test_file: "));
    assert!(
        finding.evidence.iter().any(|line| line
            == "uncredited_boundary_assertion: assert not exactly_n([], -1) (test_false)"),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn an_unasserted_boundary_call_does_not_withhold_the_repair() -> Result<(), String> {
    // The boundary input is only bound to a local; the truthiness assertion
    // checks an off-boundary call. The witness must be the asserted call.
    let finding = classify(
        "tests/test_m.py",
        "from pkg.m import exactly_n\n\n\ndef test_mixed():\n    exactly_n([], -1)\n    assert not exactly_n([], -5)\n",
    )?;

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(!has_evidence(&finding, "uncredited_boundary_assertion: "));
    assert!(
        has_evidence(&finding, "suggested_test_file: "),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn unittest_assert_false_through_a_package_reexport_withholds_the_repair() -> Result<(), String> {
    // The original more-itertools test imports the package as mi. The
    // boundary call is neither the last assertion nor the suggested test.
    const INIT: &str = "src/pkg/__init__.py";
    const EXPORT: &str = "from .m import *\n";
    let mut owners = extract_owners(Path::new(OWNER), SOURCE);
    owners.extend(extract_owners(Path::new(INIT), EXPORT));
    reexports::apply_package_reexports(
        &mut owners,
        |file| match file.to_str()? {
            OWNER => Some(SOURCE),
            INIT => Some(EXPORT),
            _ => None,
        },
        &|_| None,
        None,
        &[PathBuf::from(OWNER), PathBuf::from(INIT)],
    );
    let source = "from unittest import TestCase\nimport pkg as mi\n\nclass ExactlyNTests(TestCase):\n    def test_false(self):\n        self.assertFalse(mi.exactly_n([], -1))\n        self.assertFalse(mi.exactly_n([], -10))\n\n    def test_empty(self):\n        self.assertFalse(mi.exactly_n([], 1))\n";
    let finding = classify_with_owners("tests/test_m.py", source, &owners)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(!has_evidence(&finding, "suggested_test_file: "));
    assert!(finding.activation.missing_discriminators.is_empty());
    let witness =
        "uncredited_boundary_assertion: self.assertFalse(mi.exactly_n([], -1)) (test_false)";
    assert!(
        finding.evidence.iter().any(|line| line == witness),
        "{:?}",
        finding.evidence
    );
    let off = classify_with_owners(
        "tests/test_m.py",
        &source.replace("[], -1)", "[], -5)"),
        &owners,
    )?;
    assert!(
        has_evidence(&off, "suggested_test_file: "),
        "{:?}",
        off.evidence
    );
    assert!(!has_evidence(&off, "uncredited_boundary_assertion: "));
    Ok(())
}

#[test]
fn a_dotted_module_or_its_alias_names_the_owner() -> Result<(), String> {
    for (import, module) in [("import pkg.m", "pkg.m"), ("import pkg.m as mi", "mi")] {
        let source =
            format!("{import}\n\ndef test_false():\n    assert not {module}.exactly_n([], -1)\n");
        let finding = classify("tests/test_m.py", &source)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert!(
            has_evidence(&finding, "uncredited_boundary_assertion: "),
            "{import}: {:?}",
            finding.evidence
        );
        assert!(!has_evidence(&finding, "suggested_test_file: "));
    }
    Ok(())
}

#[test]
fn the_boundary_input_must_belong_to_the_asserted_owner_call() -> Result<(), String> {
    for other in [
        "assert not other.exactly_n([], -1)",
        "exactly_n([], -1); assert not exactly_n([], -5)",
        "assert not exactly_n([], -5), mi.exactly_n([], -1)",
        "mi.exactly_n([], -1); assert not mi.exactly_n([], -5)",
        "assert not mi.exactly_n([], -5), mi.exactly_n([], -1)",
        "mi = other\n    assert not mi.exactly_n([], -1)",
        "mi.exactly_n = other.exactly_n\n    assert not mi.exactly_n([], -1)",
        "pkg.m.exactly_n = other.exactly_n\n    assert not pkg.m.exactly_n([], -1)",
    ] {
        let source = format!(
            "import pkg.m as mi\nimport pkg.m\nimport other\nfrom pkg.m import exactly_n\n\ndef test_false():\n    assert not exactly_n([], -5)\n    {other}\n"
        );
        let finding = classify("tests/test_m.py", &source)?;
        assert!(
            !has_evidence(&finding, "uncredited_boundary_assertion: "),
            "{other}: {:?}",
            finding.evidence
        );
        assert!(
            has_evidence(&finding, "suggested_test_file: "),
            "{other}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

#[test]
fn truthiness_shapes_name_the_owner_call_and_expected_bool() {
    let read = |text: &str| truthiness_call_on(text, "f", |_| false);
    assert_eq!(
        read("assert f([], -1)"),
        Some(("f([], -1)".to_string(), true))
    );
    assert_eq!(read("assert not f(x)"), Some(("f(x)".to_string(), false)));
    assert_eq!(
        read("assert f(1) is False"),
        Some(("f(1)".to_string(), false))
    );
    assert_eq!(
        read("assert True is f(1)"),
        Some(("f(1)".to_string(), true))
    );
    assert_eq!(
        read("self.assertTrue(f(1))"),
        Some(("f(1)".to_string(), true))
    );
    assert_eq!(
        read("self.assertFalse(f(1))"),
        Some(("f(1)".to_string(), false))
    );
    assert_eq!(
        read("self.assertIs(f(1), False)"),
        Some(("f(1)".to_string(), false))
    );
    // Not this owner, not a truthiness check, or not a stock receiver.
    assert_eq!(read("assert g(1)"), None);
    assert_eq!(read("assert m.f(1)"), None);
    assert_eq!(read("assert f(1) == 2"), None);
    assert_eq!(read("assert f(1) is None"), None);
    assert_eq!(read("helper.assertFalse(f(1))"), None);
    assert_eq!(read("self.assertEqual(f(1), False)"), None);
    assert_eq!(read("assert f(1"), None);
}
