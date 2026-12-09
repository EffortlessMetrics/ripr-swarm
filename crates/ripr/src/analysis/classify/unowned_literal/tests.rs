#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::unowned_literal"))]
//! Unit tests for the unowned-literal withholding rule (#13843).

use super::*;

#[test]
fn only_a_change_confined_to_string_literals_counts() {
    for (before, after, expected) in [
        // The help-table row of #13843.
        (
            "summary: \"Print a script.\",",
            "summary: \"Print a shell script.\",",
            true,
        ),
        // Indentation differs between the diff side and the probe side.
        ("    name: \"a\",", "name: \"b\",", true),
        // Raw strings and several literals on one line.
        ("(r#\"a \"x\"\"#, \"b\")", "(r#\"c\"#, \"d\")", true),
        // A changed field name, number or call is code.
        ("summary: \"a\",", "title: \"b\",", false),
        ("row(\"a\", 1),", "row(\"b\", 2),", false),
        ("row(\"a\"),", "other(\"a\"),", false),
        // No change, no literal, and an unpaired quote keep the reading.
        ("summary: \"a\",", "summary: \"a\",", false),
        ("weight: 1,", "weight: 2,", false),
        ("continued text\",", "other text\",", false),
        // A quote inside a comment opens no literal.
        ("x: 1, // \"a\"", "x: 2, // \"a\"", false),
    ] {
        assert_eq!(
            differs_only_inside_string_literals(before, after),
            expected,
            "{before:?} -> {after:?}"
        );
    }
}
