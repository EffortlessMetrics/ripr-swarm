//! Replacement reading of the same-class caller relation (#18340 review): an
//! attribute assignment replaces the method whatever the target's shape. The
//! classifier-level tests cannot show this, because a test that names
//! `p._split` already relates to it directly.

use super::super::super::owners_tests::extract_tests;
use super::*;
use std::path::Path;

fn replaces(statement: &str) -> bool {
    let source = format!(
        "from pkg.parser import Parser\n\n\ndef test_parse():\n    p = Parser('a')\n    {statement}\n    assert p.parse('x') == ['x']\n"
    );
    let tests = extract_tests(Path::new("tests/test_parser.py"), &source);
    assert_eq!(tests.len(), 1, "fixture must collect exactly one test");
    replaces_owner_name(&tests[0], "_split")
}

#[test]
fn plain_annotated_tuple_list_starred_and_augmented_targets_replace_the_method() {
    for statement in [
        "p._split = lambda text: ['x']",
        "p._split: object = lambda text: ['x']",
        "p._split, unused = (lambda text: ['x']), 1",
        "[p._split] = [lambda text: ['x']]",
        "*p._split, rest = [1, 2]",
        "p._split += 0",
        "for p._split in [len]: pass",
        "if True:\n        p._split = len",
    ] {
        assert!(replaces(statement), "{statement}");
    }
}

#[test]
fn reads_comparisons_and_other_attributes_do_not_replace_the_method() {
    for statement in [
        "assert p._split is not None",
        "assert p._split == p._split",
        "p._split_extra = 1",
        "p.other = p._split",
        "# p._split = len",
    ] {
        assert!(!replaces(statement), "{statement}");
    }
}
