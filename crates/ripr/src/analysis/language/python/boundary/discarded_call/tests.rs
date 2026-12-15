//! #18243: a boundary call whose result no strong assertion reads does not
//! activate the boundary for an exact assertion on another call.

use super::super::super::classify::classify_change_with_source;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const SHOP: &str = "class Cache:\n    def __init__(self, maxsize):\n        self.maxsize = maxsize\n\n    def expire(self, now, deadline):\n        if now <= deadline:\n            return []\n        return [\"expired\"]\n";

fn classify(body: &str) -> Result<Finding, String> {
    let file = Path::new("shop.py");
    let owners = extract_owners(file, SHOP);
    let tests = format!(
        "import unittest\nfrom shop import Cache\n\n\ndef log(value):\n    return value\n\n\nclass CacheTest(unittest.TestCase):\n    def test_expire(self):\n        cache = Cache(1)\n{body}"
    );
    let tests = extract_tests(Path::new("tests/test_shop.py"), &tests);
    classify_change_with_source(
        file,
        6,
        "        if now <= deadline:",
        Some("        if now < deadline:"),
        &owners,
        &tests,
        Some(SHOP),
    )
    .ok_or_else(|| "the boundary change must produce a finding".to_string())
}

const OFF_BOUNDARY: &str = "        self.assertEqual([], cache.expire(1, 3))\n";

#[test]
fn a_boundary_call_whose_result_is_discarded_does_not_activate_the_boundary() -> Result<(), String>
{
    for boundary_call in [
        "        cache.expire(3, 3)\n",
        "        x = cache.expire(3, 3)\n",
        "        x = cache.expire(3, 3)\n        # x is ignored\n",
        "        cache.expire (3, 3)\n",
        "        x = cache.expire (3, 3)\n",
        "        self.assertIsNotNone(cache.expire(3, 3))\n",
    ] {
        let finding = classify(&format!("{boundary_call}{OFF_BOUNDARY}"))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{boundary_call}: {finding:?}"
        );
    }
    // The off-boundary assertion alone already reads weakly exposed.
    let finding = classify(OFF_BOUNDARY)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_boundary_call_a_strong_assertion_reads_keeps_the_credit() -> Result<(), String> {
    for body in [
        // Asserted directly.
        "        self.assertEqual([], cache.expire(3, 3))\n",
        // A call nested in a block keeps its earlier reading.
        "        with self.subTest():\n            cache.expire(3, 3)\n        self.assertEqual([], cache.expire(1, 3))\n",
        // A trailing comment does not hide the strong assertion (#18757
        // review), with or without a parenthesis in it.
        "        self.assertEqual([], cache.expire(3, 3))  # boundary\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual([], cache.expire(3, 3))  # see (note)\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual([], cache.expire(1, 3))\n        self.assertEqual([], cache.expire(3, 3))  # boundary\n",
        "        assert cache.expire(3, 3) == []  # boundary\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual([], cache.expire(3, 3))  # boundary\n",
        "        assert cache.expire(3, 3) == []  # c\n",
        // Other strong spellings and layouts.
        "        self.assertEqual([], cache.expire(3, 3))\n        self.assertEqual([], cache.expire(1, 3))\n",
        "        self.assertEqual(\n            [], cache.expire(3, 3)\n        )\n",
        "        self.assertEqual([], cache.expire(3, 3)); x = 1\n",
        "        assert cache.expire(3, 3) == []\n",
        "        x = cache.expire(3, 3)\n        assert x == []\n",
        // Beside a discarded off-boundary call.
        "        cache.expire(1, 3)\n        self.assertEqual([], cache.expire(3, 3))\n",
        // Passed to another call as an argument.
        "        log(cache.expire(3, 3))\n        self.assertEqual([], cache.expire(1, 3))\n",
        // Passed on through an unread binding.
        "        x = log(cache.expire(3, 3))\n        self.assertEqual([], cache.expire(1, 3))\n",
        // Nested deeper inside another call's arguments.
        "        log([cache.expire(3, 3)])\n        self.assertEqual([], cache.expire(1, 3))\n",
        // Bound, then passed on to the name a strong assertion reads.
        "        x = cache.expire(3, 3)\n        y = x\n        self.assertEqual([], y)\n        self.assertEqual([], cache.expire(1, 3))\n",
    ] {
        let finding = classify(body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
    }
    Ok(())
}
