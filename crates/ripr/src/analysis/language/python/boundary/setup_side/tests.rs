//! #18246: an owner call the runner makes outside the related test bodies
//! withholds the boundary repair target; setup code that never names the
//! owner does not.

use super::super::super::classify;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const OWNER: &str = "def check(retries=3):\n    if retries <= 0:\n        raise ValueError(\"retries\")\n    return retries\n";
const OLD_LINE: &str = "    if retries < 0:";

fn finding(test_source: &str) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/shop.py"), OWNER);
    let tests = extract_tests(Path::new("tests/test_shop.py"), test_source);
    classify::classify_change_with_context(
        Path::new("src/shop.py"),
        2,
        "    if retries <= 0:",
        Some(OLD_LINE),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        Some(OWNER),
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

fn discriminators(finding: &Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect()
}

/// Weak, with no repair target, and a reason naming the unread code.
fn assert_withheld(test_source: &str) -> Result<(), String> {
    let finding = finding(test_source)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&finding), Vec::<String>::new());
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("code outside the test functions")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_module_level_owner_call_withholds_the_boundary_target() -> Result<(), String> {
    assert_withheld(
        "from src.shop import check\n\nZERO = check(0)\n\n\ndef test_a():\n    assert check(2) == 2\n\n\ndef test_b():\n    assert ZERO == 0\n",
    )
}

#[test]
fn a_setup_hook_owner_call_withholds_the_boundary_target() -> Result<(), String> {
    assert_withheld(
        "import unittest\n\nfrom src.shop import check\n\n\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.zero = check(0)\n\n    def test_a(self):\n        self.assertEqual(check(2), 2)\n\n    def test_b(self):\n        self.assertEqual(self.zero, 0)\n",
    )
}

#[test]
fn a_same_file_fixture_owner_call_withholds_the_boundary_target() -> Result<(), String> {
    assert_withheld(
        "import pytest\n\nfrom src.shop import check\n\n\n@pytest.fixture\ndef zero():\n    return check(0)\n\n\ndef test_a():\n    assert check(2) == 2\n\n\ndef test_b(zero):\n    assert zero == 0\n",
    )
}

#[test]
fn a_helper_or_aliased_owner_call_withholds_the_boundary_target() -> Result<(), String> {
    assert_withheld(
        "from src.shop import check\n\n\ndef _zero():\n    return check(0) + 0\n\n\ndef test_a():\n    assert check(2) == 2\n\n\ndef test_b():\n    assert _zero() == 0\n",
    )?;
    assert_withheld(
        "from src.shop import check as chk\n\nZERO = chk(0)\n\n\ndef test_a():\n    assert chk(2) == 2\n\n\ndef test_b():\n    assert ZERO == 0\n",
    )
}

/// Outside code the token scan cannot read (an f-string that quotes around a
/// replacement field) may name the owner, so it withholds too.
#[test]
fn unreadable_outside_code_withholds_the_boundary_target() -> Result<(), String> {
    assert_withheld(
        "from src.shop import check\n\nLABEL = f'\"{1}\"'\n\n\ndef test_a():\n    assert check(2) == 2\n",
    )
}

#[test]
fn setup_code_that_never_names_the_owner_keeps_the_boundary_target() -> Result<(), String> {
    for source in [
        "from src.shop import check\n\n\ndef test_a():\n    assert check(2) == 2\n",
        "import unittest\n\nfrom src.shop import check\n\nDEFAULT = 3\n\n\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.default = DEFAULT\n\n    def test_a(self):\n        self.assertEqual(check(2), 2)\n",
    ] {
        let finding = finding(source)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert_eq!(discriminators(&finding), vec!["retries == 0".to_string()]);
    }
    Ok(())
}

/// A test body call on the boundary still credits: the setup-side call only
/// withholds a missing target, never an observed one.
#[test]
fn an_observed_boundary_call_still_credits_beside_setup_code() -> Result<(), String> {
    for setup in ["", "ZERO = check(0)\n"] {
        let finding = finding(&format!(
            "from src.shop import check\n\n{setup}\n\ndef test_a():\n    assert check(0) == 0\n\n\ndef test_b():\n    assert check(1) == 1\n"
        ))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{setup:?}");
    }
    Ok(())
}
