//! #17435: which call in a membership assertion is the changed owner.

use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::*;

const BEFORE: &str = "    return args + tuple(map(type, args))";
const AFTER: &str = "    return args + tuple(map(type, args[1:]))";

/// Whether the finding for the edited key builder discloses a membership
/// assertion, and whether it still names a test to repair.
fn withheld_and_card(test: &str) -> Result<(bool, bool), String> {
    let owners = extract_owners(
        Path::new("src/pkg/keys.py"),
        &format!("def typedkey(*args):\n{AFTER}\n"),
    );
    let tests = extract_tests(Path::new("tests/test_keys.py"), test);
    let finding = classify_change_with_old(
        Path::new("src/pkg/keys.py"),
        2,
        AFTER,
        Some(BEFORE),
        &owners,
        &tests,
    )
    .ok_or_else(|| format!("changed return should have a finding: {test}"))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{test}");
    let has = |prefix: &str| finding.evidence.iter().any(|line| line.starts_with(prefix));
    Ok((
        has("uncredited_membership_assertion: "),
        has("suggested_test_file: "),
    ))
}

#[test]
fn an_imported_alias_of_the_owner_withholds_the_card() -> Result<(), String> {
    for test in [
        "from pkg.keys import typedkey as key\n\ndef test_cache():\n    cache = {key(1): 0}\n    assert key(1.0) not in cache\n",
        "import unittest\nfrom pkg.keys import typedkey as key\n\nclass KeyTests(unittest.TestCase):\n    def test_cache(self):\n        cache = {key(1): 0}\n        self.assertNotIn(key(1.0), cache)\n",
        "import pkg.keys as k\n\ndef test_cache():\n    cache = {k.typedkey(1): 0}\n    assert k.typedkey(1.0) not in cache\n",
        "from pkg.keys import typedkey\n\ndef test_cache():\n    assert typedkey(1.0) in {(1.0, float)}\n",
    ] {
        assert_eq!(withheld_and_card(test)?, (true, false), "{test}");
    }
    Ok(())
}

#[test]
fn a_same_named_function_from_another_module_keeps_the_card() -> Result<(), String> {
    for test in [
        "import pkg.keys\nimport other\n\ndef test_cache():\n    cache = {pkg.keys.typedkey(1): 0}\n    assert other.typedkey(1.0) not in cache\n",
        // The alias is a different function, so its membership says nothing.
        "import pkg.keys\nfrom other import build as key\n\ndef test_cache():\n    cache = {pkg.keys.typedkey(1): 0}\n    assert key(1.0) not in cache\n",
        // The owner only in the message or on the collection side.
        "import unittest\nimport pkg.keys\n\nclass KeyTests(unittest.TestCase):\n    def test_cache(self):\n        self.assertIn(1, {1}, pkg.keys.typedkey(1.0))\n",
        "import unittest\nimport pkg.keys\n\nclass KeyTests(unittest.TestCase):\n    def test_cache(self):\n        self.assertIn(1.0, pkg.keys.typedkey(1.0))\n",
    ] {
        assert_eq!(withheld_and_card(test)?, (false, true), "{test}");
    }
    Ok(())
}
