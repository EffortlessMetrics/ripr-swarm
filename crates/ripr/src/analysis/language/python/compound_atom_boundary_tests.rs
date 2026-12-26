#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Compound predicate atoms on receiver state (#18217).

use super::classify::{classify_change_with_old, classify_change_with_source};
use super::owners_tests::{extract_owners, extract_tests};
use super::related_tests::apply_class_facts;
use crate::domain::ExposureClass;
use std::path::Path;

const COMPOUND_GUARD_SOURCE: &str = "class Version:\n    def __init__(self, patch, pre=None):\n        self.patch = patch\n        self.pre = pre\n        self.minor = 0\n\n    @classmethod\n    def parse(cls, text):\n        parts = text.split(\"-\")\n        if len(parts) > 1:\n            return cls(int(parts[0]), parts[1])\n        return cls(int(parts[0]))\n\n    def bump_pre(self, token=\"rc\"):\n        if token == \"\" or (token == \"rc\" and self.minor == self.patch == 0):\n            pre = \"1\"\n        else:\n            pre = token + \".1\"\n        return Version(self.patch, pre)\n";

const NEXT_SOURCE: &str = "class Version:\n    def __init__(self, major, minor, patch, prerelease=None):\n        self.major = major\n        self.minor = minor\n        self.patch = patch\n        self.prerelease = prerelease\n\n    @classmethod\n    def parse(cls, text):\n        core = text.split(\"-\", 1)[0]\n        parts = core.split(\".\")\n        return cls(int(parts[0]), int(parts[1]), int(parts[2]))\n\n    def next_version(self, part):\n        version = self\n        if (\n            part == \"patch\"\n            or (part == \"minor\" and version.patch == 0)\n            or (part == \"major\" and version.minor == version.patch == 0)\n        ):\n            if part == \"major\":\n                return Version(self.major + 1, 0, 0)\n            if part == \"minor\":\n                return Version(self.major, self.minor + 1, 0)\n        return Version(self.major, self.minor, self.patch)\n";

const GUARD_LINE: usize = 15;
const GUARD_BEFORE: &str =
    "        if token == \"\" or (token == \"rc\" and self.minor == self.patch == 0):";
const GUARD_RECEIVER_GTE: &str =
    "        if token == \"\" or (token == \"rc\" and self.minor == self.patch >= 0):";
const GUARD_RECEIVER_LTE: &str =
    "        if token == \"\" or (token == \"rc\" and self.minor <= self.patch == 0):";
const GUARD_PARAMETER_SIBLING: &str =
    "        if token != \"\" or (token == \"rc\" and self.minor == self.patch == 0):";

const EMPTY_TOKEN_TEST: &str = "from src.subject import Version\n\n\ndef test_empty_token():\n    v = Version.parse(\"5\")\n    out = v.bump_pre(\"\")\n    assert out == Version(5, \"1\")\n";

const ZERO_PATCH_RC_TEST: &str = "from src.subject import Version\n\n\ndef test_zero_patch_rc():\n    v = Version(0)\n    out = v.bump_pre(\"rc\")\n    assert out == Version(0, \"1\")\n";

fn classify_bump(tests: &str, after: &str) -> Result<crate::domain::Finding, String> {
    let file = Path::new("src/subject.py");
    let mut owners = extract_owners(file, COMPOUND_GUARD_SOURCE);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    classify_change_with_source(
        file,
        GUARD_LINE,
        after,
        Some(GUARD_BEFORE),
        &owners,
        &tests,
        Some(COMPOUND_GUARD_SOURCE),
    )
    .ok_or_else(|| "compound fixture must yield a finding".to_string())
}

#[test]
fn gte_receiver_atom_in_compound_reads_weakly_exposed() -> Result<(), String> {
    let finding = classify_bump(ZERO_PATCH_RC_TEST, GUARD_RECEIVER_GTE)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn lte_equivalence_receiver_atom_reads_weakly_exposed() -> Result<(), String> {
    let finding = classify_bump(ZERO_PATCH_RC_TEST, GUARD_RECEIVER_LTE)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn parameter_only_sibling_edit_stays_exposed_when_tests_discriminate() -> Result<(), String> {
    let finding = classify_bump(EMPTY_TOKEN_TEST, GUARD_PARAMETER_SIBLING)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn single_atom_parameter_boundary_still_credits_exposed() -> Result<(), String> {
    let source =
        "def discount(quantity):\n    if quantity >= 100:\n        return 0.15\n    return 0.0\n";
    let tests = "from src.subject import discount\n\n\ndef test_discount_at_threshold():\n    assert discount(100) == 0.15\n";
    let owners = extract_owners(Path::new("src/subject.py"), source);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    let finding = classify_change_with_old(
        Path::new("src/subject.py"),
        2,
        "    if quantity >= 100:",
        Some("    if quantity > 100:"),
        &owners,
        &tests,
    )
    .ok_or("single-atom boundary fixture must produce a finding")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn minimized_next_version_major_atom_reads_weakly_exposed() -> Result<(), String> {
    let tests = "from src.subject import Version\n\n\ndef test_next_major_from_prerelease():\n    ver = Version.parse(\"1.1.1-rc.1\")\n    out = ver.next_version(\"major\")\n    assert out == Version(2, 0, 0)\n";
    let file = Path::new("src/subject.py");
    let mut owners = extract_owners(file, NEXT_SOURCE);
    apply_class_facts(&mut owners);
    let tests = extract_tests(Path::new("tests/test_subject.py"), tests);
    let finding = classify_change_with_source(
        file,
        19,
        r#"            or (part == "major" and version.minor == version.patch >= 0)"#,
        Some(r#"            or (part == "major" and version.minor == version.patch == 0)"#),
        &owners,
        &tests,
        Some(NEXT_SOURCE),
    )
    .ok_or_else(|| "next_version fixture must yield a finding".to_string())?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}
