//! A changed method default that every test passes reads no `exposed` (#21821).

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;
use std::path::Path;

const OWNER_FILE: &str = "demo.py";
const TEST_FILE: &str = "tests/test_demo.py";
const IMPORTS: &str = "from demo import Box\n\n\n";

/// The class of the header on line `line` of `owner`, which was `old`.
fn classify_header(
    owner: &str,
    line: usize,
    old: &str,
    tests: &str,
) -> Result<ExposureClass, String> {
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), &format!("{IMPORTS}{tests}"));
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or("owner has no such line")?;
    classify::classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old),
        &owners,
        &tests,
        classify::PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const METHOD: &str = "class Box:\n    def dump(self, n=2):\n        return n\n";
const METHOD_OLD: &str = "    def dump(self, n=1):";

fn method(tests: &str) -> Result<ExposureClass, String> {
    classify_header(METHOD, 2, METHOD_OLD, tests)
}

#[test]
fn a_method_default_every_call_passes_is_not_credited() -> Result<(), String> {
    for tests in [
        "def test_a():\n    assert Box().dump(7) == 7\n",
        "def test_a():\n    b = Box()\n    assert b.dump(7) == 7\n",
        "def test_a():\n    assert Box().dump(n=7) == 7\n",
    ] {
        assert_eq!(method(tests)?, ExposureClass::WeaklyExposed, "{tests}");
    }
    Ok(())
}

#[test]
fn a_call_that_reaches_the_default_keeps_the_credit() -> Result<(), String> {
    for tests in [
        "def test_a():\n    assert Box().dump() == 2\n",
        "def test_a():\n    assert Box().dump(7) == 7\n    assert Box().dump() == 2\n",
    ] {
        assert_eq!(method(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn a_default_after_a_required_parameter_counts_the_receiver() -> Result<(), String> {
    let owner = "class Box:\n    def dump(self, n, k=2):\n        return n + k\n";
    let old = "    def dump(self, n, k=1):";
    // One argument fills `n` only: the default is reached.
    assert_eq!(
        classify_header(
            owner,
            2,
            old,
            "def test_a():\n    assert Box().dump(7) == 9\n"
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify_header(
            owner,
            2,
            old,
            "def test_a():\n    assert Box().dump(7, 1) == 8\n"
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn static_and_class_methods_are_read_by_their_own_first_parameter() -> Result<(), String> {
    let static_owner = "class Box:\n    @staticmethod\n    def dump(n=2):\n        return n\n";
    let class_owner = "class Box:\n    @classmethod\n    def dump(cls, n=2):\n        return n\n";
    let call = "def test_a():\n    assert Box.dump(7) == 7\n";
    assert_eq!(
        classify_header(static_owner, 3, "    def dump(n=1):", call)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        classify_header(class_owner, 3, "    def dump(cls, n=1):", call)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_call_the_reader_cannot_place_keeps_the_reading() -> Result<(), String> {
    for tests in [
        // The test fills `self` itself.
        "def test_a():\n    b = Box()\n    assert Box.dump(b, 7) == 7\n",
        // An unpacked argument.
        "def test_a():\n    args = [7]\n    assert Box().dump(*args) == 7\n",
    ] {
        assert_eq!(method(tests)?, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}
