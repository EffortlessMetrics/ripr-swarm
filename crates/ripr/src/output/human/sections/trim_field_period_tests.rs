#![cfg(not(ripr_lib_test_skip = "output"))]
use super::trim_field_period;

#[test]
fn strips_a_single_trailing_period() {
    assert_eq!(
        trim_field_period("add a co-located test so an assertion can notice if it is wrong."),
        "add a co-located test so an assertion can notice if it is wrong"
    );
}

#[test]
fn keeps_ellipsis_and_abbreviation_dots() {
    // Gemini review on #8096: trim_end_matches('.') also ate ellipses.
    assert_eq!(
        trim_field_period("TypeScript preview advisory: ..."),
        "TypeScript preview advisory: ..."
    );
    assert_eq!(trim_field_period("ends with two.."), "ends with two..");
    assert_eq!(trim_field_period("no period"), "no period");
}

#[test]
fn keeps_a_dot_that_names_the_root_path() {
    // #17783: the human Evidence list printed `typescript_package_root: `
    // (trailing space) for a package at the repository root.
    assert_eq!(
        trim_field_period("typescript_package_root: ."),
        "typescript_package_root: ."
    );
    assert_eq!(trim_field_period("root: src/."), "root: src/.");
    assert_eq!(trim_field_period("ends a sentence."), "ends a sentence");
}
