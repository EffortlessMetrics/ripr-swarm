use super::super::owners_tests::extract_tests;
use std::path::Path;

fn methods(source: &str, qualified: &str) -> Result<(bool, bool), String> {
    let tests = extract_tests(Path::new("tests/test_keys.py"), source);
    let test = tests
        .iter()
        .find(|t| t.qualified_name == qualified)
        .ok_or_else(|| format!("missing collected test {qualified}"))?;
    Ok((
        test.has_standard_membership_assertion("assertIn"),
        test.has_standard_membership_assertion("assertNotIn"),
    ))
}

#[test]
fn a_unittest_consumer_can_supply_assertions_to_a_local_mixin() -> Result<(), String> {
    let source = "import unittest\n\nclass KeyMixin:\n    def test_cache(self):\n        self.assertNotIn(1, {})\n\nclass CacheWrapperTest(unittest.TestCase, KeyMixin):\n    pass\n";
    assert_eq!(
        methods(source, "CacheWrapperTest.test_cache")?,
        (true, true)
    );
    Ok(())
}

#[test]
fn membership_methods_are_resolved_individually_on_the_consumer() -> Result<(), String> {
    let source = "from unittest import TestCase\n\nclass Case(TestCase):\n    def assertNotIn(self, *args):\n        pass\n    def test_key(self):\n        self.assertNotIn(1, {})\n";
    assert_eq!(methods(source, "Case.test_key")?, (true, false));
    let assigned = source.replace(
        "def assertNotIn(self, *args):\n        pass",
        "assertNotIn = lambda *args: None",
    );
    assert_eq!(methods(&assigned, "Case.test_key")?, (true, false));
    Ok(())
}

#[test]
fn a_pytest_helper_and_rebound_receivers_do_not_resolve_to_unittest() -> Result<(), String> {
    let plain = "class TestKeys:\n    def assertNotIn(self, *args):\n        pass\n    def test_key(self):\n        self.assertNotIn(1, {})\n";
    assert_eq!(methods(plain, "TestKeys.test_key")?, (false, false));
    let source = "import unittest\n\nclass Case(unittest.TestCase):\n    def test_key(self):\n        self.assertNotIn = lambda *args: None\n        self.assertNotIn(1, {})\n";
    assert_eq!(methods(source, "Case.test_key")?, (true, false));
    let other = source.replace("self.assertNotIn = lambda *args: None", "self = Other()");
    assert_eq!(methods(&other, "Case.test_key")?, (false, false));
    let fake = "import unittest\nunittest = fake_module\n\nclass TestKeys(unittest.TestCase):\n    def test_key(self):\n        self.assertNotIn(1, {})\n";
    assert_eq!(methods(fake, "TestKeys.test_key")?, (false, false));
    Ok(())
}
