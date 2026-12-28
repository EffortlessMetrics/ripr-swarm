#![cfg(not(ripr_lib_test_skip = "analysis::language::go"))]

use super::{matches, split};
use std::path::Path;

#[test]
fn a_directive_can_hold_several_patterns() {
    assert_eq!(
        split(" a.txt \"b c.txt\"\t`d e/*`  all:web"),
        ["a.txt", "b c.txt", "d e/*", "all:web"]
    );
}

#[test]
fn a_pattern_names_a_file_or_a_directory_above_it() {
    for (pattern, file, expected) in [
        ("greeting.txt", "greeting.txt", true),
        ("greeting.txt", "sub/greeting.txt", false),
        ("web", "web/css/site.css", true),
        ("all:web", "web/.hidden", true),
        ("web/*", "web/index.html", true),
        ("web/*.html", "web/index.html", true),
        ("web/*.html", "web/index.css", false),
        ("t*s/a*b*c", "tests/aXbYc", true),
        ("t*s/a*b*c", "tests/acb", false),
        ("*.txt", "README.md", false),
        ("file?.txt", "file1.txt", true),
    ] {
        assert_eq!(
            matches(pattern, Path::new(file)),
            expected,
            "{pattern} {file}"
        );
    }
}
