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

#[test]
fn given_a_dynamic_attribute_write_in_the_file_then_the_flag_is_not_evaluated() {
    for set_up in [
        "        vars(self).update(load_settings())",
        "        self.__dict__.update(load_settings())",
        "        for key, value in load_settings():\n            setattr(self, key, value)",
    ] {
        let source = unittest_class(
            &format!("enabled = False\n\n    def setUp(self):\n{set_up}"),
            GATED,
        );
        assert_eq!(assertions_of(&source, "test_one"), 1, "{set_up}");
    }
}

#[test]
fn given_a_process_exit_in_the_taken_arm_then_later_assertions_stay_read() {
    // `sys.exit` is often stubbed to return in tests; only return, raise and
    // framework skips end the live body.
    for exit in ["sys.exit(0)", "os._exit(0)", "exit()"] {
        let source = format!(
            "import os\nimport sys\n\nfrom pkg.sizes import size\n\n\ndef test_one():\n    if True:\n        {exit}\n    assert size(1) == '1 Byte'\n"
        );
        assert_eq!(assertions_of(&source, "test_one"), 1, "{exit}");
    }
    let skipped = "import pytest\n\nfrom pkg.sizes import size\n\n\ndef test_one():\n    if True:\n        pytest.skip('off')\n    assert size(1) == '1 Byte'\n";
    assert_eq!(assertions_of(skipped, "test_one"), 0);
}

#[test]
fn given_statements_after_the_exit_in_the_taken_arm_then_they_are_not_read() {
    let source = "import pytest\n\nfrom pkg.sizes import size\n\n\ndef test_one():\n    with pytest.raises(ValueError) as caught:\n        size(-1)\n    if True:\n        pytest.skip('off')\n        assert str(caught.value) == 'negative size'\n";
    let tests = extract_tests(Path::new("tests/test_sizes.py"), source);
    let test = tests.iter().find(|candidate| candidate.name == "test_one");
    assert!(test.is_some(), "fixture must define test_one");
    let exact = test.map_or(0, |test| {
        test.assertions
            .iter()
            .filter(|assertion| {
                assertion.text.contains("negative size")
                    || assertion.gate_text.contains("negative size")
            })
            .count()
    });
    assert_eq!(exact, 0, "{:?}", test.map(|test| &test.assertions));
}

/// The early exit recorded on the named test of `source` (#19498).
fn taken_exit_of(source: &str, test: &str) -> Option<super::TakenExit> {
    extract_tests(Path::new("tests/test_sizes.py"), source)
        .into_iter()
        .find(|candidate| candidate.name == test)
        .and_then(|found| found.taken_exit)
}

#[test]
fn given_a_taken_exit_that_hides_an_assertion_then_the_test_names_its_line_and_condition() {
    assert_eq!(
        taken_exit_of(&unittest_class("enabled = False", GATED), "test_one"),
        Some(super::TakenExit {
            line: 10,
            condition: "not self.enabled".to_string(),
        })
    );
    // The untaken exit and a condition the source cannot settle name none.
    assert_eq!(
        taken_exit_of(&unittest_class("enabled = True", GATED), "test_one"),
        None
    );
    assert_eq!(
        taken_exit_of(&unittest_class("enabled = flag()", GATED), "test_one"),
        None
    );
    // A taken exit with every assertion before it hides nothing.
    let before = "        self.assertEqual(size(1), \"1 Byte\")\n        if not self.enabled:\n            return\n        print(size(2))\n";
    assert_eq!(
        taken_exit_of(&unittest_class("enabled = False", before), "test_one"),
        None
    );
}
