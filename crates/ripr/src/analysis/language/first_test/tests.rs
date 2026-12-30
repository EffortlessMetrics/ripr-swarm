use super::sources_may_hold_tests;

#[test]
fn a_source_that_names_a_test_library_may_hold_tests() {
    assert!(sources_may_hold_tests([
        "x = 1\n",
        "import unittest\nclass Fee(unittest.TestCase): ...\n",
    ]));
    assert!(sources_may_hold_tests(["import test from 'node:test';\n"]));
}

#[test]
fn plain_production_sources_hold_no_tests() {
    assert!(!sources_may_hold_tests([
        "def fee(amount):\n    return 5\n",
        "export const fee = 5;\n",
        "import { weave } from 'tapestry';\nimport { brew } from \"java\";\n",
    ]));
}
