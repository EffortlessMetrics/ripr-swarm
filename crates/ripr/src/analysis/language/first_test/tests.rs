#![cfg(not(ripr_lib_test_skip = "analysis::language::first_test"))]
use super::source_text_may_hold_tests;

fn sources_may_hold_tests(sources: &[&str]) -> bool {
    sources.iter().copied().any(source_text_may_hold_tests)
}

#[test]
fn a_source_that_names_a_test_library_may_hold_tests() {
    assert!(sources_may_hold_tests(&[
        "x = 1\n",
        "import unittest\nclass Fee(unittest.TestCase): ...\n",
    ]));
    assert!(sources_may_hold_tests(&["import test from 'node:test';\n"]));
}

#[test]
fn plain_production_sources_hold_no_tests() {
    assert!(!sources_may_hold_tests(&[
        "def fee(amount):\n    return 5\n",
        "export const fee = 5;\n",
        "import { weave } from 'tapestry';\nimport { brew } from \"java\";\n",
    ]));
}

#[cfg(feature = "lang-python")]
#[test]
fn a_doctest_prompt_in_source_may_hold_tests() {
    assert!(super::python_source_may_hold_unindexed_tests(
        "def fee(x):\n    \"\"\"\n    >>> fee(1)\n    2\n    \"\"\"\n    return x\n",
    ));
}

#[test]
fn unsigned_right_shift_does_not_count_as_a_doctest_prompt() {
    assert!(!source_text_may_hold_tests(
        "export function fee(x: number): number {\n  return x >>> 2;\n}\n",
    ));
}
