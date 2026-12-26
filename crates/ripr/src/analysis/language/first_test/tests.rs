use super::sources_may_hold_tests;

#[test]
fn a_source_that_names_a_test_library_may_hold_tests() {
    assert!(sources_may_hold_tests([
        "x = 1\n",
        "import unittest\nclass Fee(unittest.TestCase): ...\n",
    ]));
    for source in [
        "import test from 'node:test';\n",
        "test.each([[100, 1]])('fee', (a, b) => { expect(fee(a)).toBe(b); });\n",
        "import assert from 'assert/strict';\nassert.equal(fee(100), 1);\n",
        "import { test } from '@japa/runner';\ntest('fee', ({ assert }) => {});\n",
        "require('should');\nit(\"adds\", () => { fee(1).should.equal(1); });\n",
    ] {
        assert!(sources_may_hold_tests([source]), "{source}");
    }
}

#[test]
fn plain_production_sources_hold_no_tests() {
    assert!(!sources_may_hold_tests([
        "def fee(amount):\n    return 5\n",
        "export const fee = 5;\n",
        "bus.emit('paid');\nif (/^a/.test('abc')) submit(\"x\");\n",
        "import { weave } from 'tapestry';\nimport { brew } from \"java\";\n",
    ]));
}
