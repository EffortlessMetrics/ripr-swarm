//! #18853: assertions after an early exit the test body is known to take
//! are not read; an exit the source cannot settle keeps them.

use super::super::super::owners_tests::extract_tests;
use std::path::Path;

/// Assertions read for the named test of `source`.
fn assertions_of(source: &str, test: &str) -> usize {
    let tests = extract_tests(Path::new("tests/test_sizes.py"), source);
    let found = tests.iter().find(|candidate| candidate.name == test);
    assert!(found.is_some(), "fixture must define {test}: {source}");
    found.map_or(usize::MAX, |found| found.assertions.len())
}

fn unittest_class(attribute: &str, body: &str) -> String {
    format!(
        "import unittest\n\nfrom pkg.sizes import size\n\n\nclass SizeTest(unittest.TestCase):\n    {attribute}\n\n    def test_one(self):\n{body}"
    )
}

const GATED: &str = "        if not self.enabled:\n            return\n        self.assertEqual(size(1), \"1 Byte\")\n";

#[test]
fn given_a_false_class_flag_gating_a_return_then_the_later_assertion_is_not_read() {
    assert_eq!(
        assertions_of(&unittest_class("enabled = False", GATED), "test_one"),
        0
    );
    for exit in [
        "return",
        "self.skipTest('off')",
        "raise unittest.SkipTest('off')",
    ] {
        let body = format!(
            "        if not self.enabled:\n            {exit}\n        self.assertEqual(size(1), \"1 Byte\")\n"
        );
        assert_eq!(
            assertions_of(&unittest_class("enabled = False", &body), "test_one"),
            0,
            "{exit}"
        );
    }
    let positive = "        if self.disabled:\n            return\n        self.assertEqual(size(1), \"1 Byte\")\n";
    assert_eq!(
        assertions_of(&unittest_class("disabled = True", positive), "test_one"),
        0
    );
}

#[test]
fn given_a_true_class_flag_then_the_assertion_after_the_untaken_return_is_read() {
    assert_eq!(
        assertions_of(&unittest_class("enabled = True", GATED), "test_one"),
        1
    );
}

#[test]
fn given_a_flag_the_file_can_rebind_then_the_assertion_stays_read() {
    // (class attribute line, extra module text): each is a write or another
    // spelling of the name the gate does not evaluate.
    for (attribute, extra) in [
        ("enabled = False", "\n\nSizeTest.enabled = True\n"),
        (
            "enabled = False",
            "\n\nsetattr(SizeTest, 'enabled', True)\n",
        ),
        (
            "enabled = False",
            "\n\nclass Other(unittest.TestCase):\n    enabled = True\n",
        ),
        ("enabled = False\n    enabled = True", ""),
        ("enabled = flag()", ""),
        ("enabled: bool = False", ""),
    ] {
        let source = format!("{}{extra}", unittest_class(attribute, GATED));
        assert_eq!(assertions_of(&source, "test_one"), 1, "{attribute} {extra}");
    }
    let set_up = unittest_class(
        "enabled = False\n\n    def setUp(self):\n        self.enabled = True",
        GATED,
    );
    assert_eq!(assertions_of(&set_up, "test_one"), 1);
}

#[test]
fn given_a_subclassed_class_then_its_flag_is_not_evaluated() {
    let source = format!(
        "{}\n\nclass EnabledSizeTest(SizeTest):\n    enabled = True\n",
        unittest_class("enabled = False", GATED)
    );
    assert_eq!(assertions_of(&source, "test_one"), 1);
}

#[test]
fn given_a_literal_test_local_flag_then_a_taken_return_drops_the_assertion() {
    let source = |binding: &str| {
        format!(
            "from pkg.sizes import size\n\n\ndef test_one():\n    {binding}\n    if not enabled:\n        return\n    assert size(1) == \"1 Byte\"\n"
        )
    };
    assert_eq!(assertions_of(&source("enabled = False"), "test_one"), 0);
    assert_eq!(assertions_of(&source("enabled = True"), "test_one"), 1);
    assert_eq!(assertions_of(&source("enabled = flag()"), "test_one"), 1);
    assert_eq!(
        assertions_of(&source("enabled = False\n    enabled = flag()"), "test_one"),
        1
    );
}

#[test]
fn given_a_condition_on_test_data_then_the_assertion_stays_read() {
    for body in [
        "    total = size(3)\n    if total == '':\n        return\n    assert size(1) == '1 Byte'\n",
        "    if size(1):\n        return\n    assert size(1) == '1 Byte'\n",
        "    if not ENABLED:\n        return\n    assert size(1) == '1 Byte'\n",
        "    if not False and other():\n        return\n    assert size(1) == '1 Byte'\n",
    ] {
        let source = format!("from pkg.sizes import size\n\n\ndef test_one():\n{body}");
        assert_eq!(assertions_of(&source, "test_one"), 1, "{body}");
    }
}

#[test]
fn given_a_taken_arm_then_assertions_before_its_exit_are_read() {
    let source = "from pkg.sizes import size\n\n\ndef test_one():\n    if True:\n        assert size(2) == '2B'\n        return\n    else:\n        assert size(3) == '3B'\n    assert size(1) == '1 Byte'\n";
    assert_eq!(assertions_of(source, "test_one"), 1);
    let untaken = "from pkg.sizes import size\n\n\ndef test_one():\n    if False:\n        return\n    assert size(1) == '1 Byte'\n";
    assert_eq!(assertions_of(untaken, "test_one"), 1);
}
