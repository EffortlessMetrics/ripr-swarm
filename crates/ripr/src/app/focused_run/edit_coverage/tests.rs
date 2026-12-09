#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;

const BEFORE: &str = "#[test]\nfn below() { assert_eq!(1, 1); }\n";

#[test]
fn an_added_or_changed_test_is_edited_and_an_untouched_sibling_is_not() {
    let added = format!("{BEFORE}#[test]\nfn boundary() {{ assert_eq!(2, 2); }}\n");
    let edited = edited_tests("tests/p.rs", BEFORE, &added);
    assert_eq!(edited, Some(BTreeSet::from(["boundary".to_string()])));
    let changed = "#[test]\nfn below() { assert_eq!(1, 2); }\n";
    assert_eq!(
        edited_tests("tests/p.rs", BEFORE, changed),
        Some(BTreeSet::from(["below".to_string()]))
    );
    assert_eq!(
        edited_tests("tests/p.rs", BEFORE, BEFORE),
        Some(BTreeSet::new())
    );
    assert_eq!(edited_tests("tests/p.rs", BEFORE, "fn broken( {"), None);
    // Removing one `cfg` twin leaves the survivor looking added; the
    // ambiguous start text reads as unattributable instead.
    let twins = "#[cfg(unix)]\n#[test]\nfn os() { assert_eq!(1, 1); }\n#[cfg(not(unix))]\n#[test]\nfn os() { assert_eq!(2, 2); }\n";
    let survivor = "#[cfg(unix)]\n#[test]\nfn os() { assert_eq!(1, 1); }\n";
    assert_eq!(edited_tests("tests/p.rs", twins, survivor), None);
    assert_eq!(edited_tests("tests/p.rs", survivor, twins), None);
    assert_eq!(
        edited_tests("tests/p.rs", survivor, survivor),
        Some(BTreeSet::new())
    );
}

#[test]
fn only_a_ran_edited_test_covers_the_edit() {
    let edited = BTreeSet::from(["boundary".to_string()]);
    assert_eq!(
        coverage(Some(&edited), &["below", "boundary"]),
        EditedTestCoverage::Covered
    );
    assert_eq!(
        coverage(Some(&edited), &["below"]),
        EditedTestCoverage::NotCovered
    );
    assert_eq!(coverage(None, &["boundary"]), EditedTestCoverage::Unknown);
    assert_eq!(
        coverage(Some(&BTreeSet::new()), &["boundary"]),
        EditedTestCoverage::Unknown
    );
    // No attributed ran test reads as unknown, never as not covered.
    assert_eq!(coverage(Some(&edited), &[]), EditedTestCoverage::Unknown);
    for coverage in [
        EditedTestCoverage::Covered,
        EditedTestCoverage::NotCovered,
        EditedTestCoverage::Unknown,
    ] {
        assert_eq!(EditedTestCoverage::parse(coverage.as_str()), Some(coverage));
    }
    assert_eq!(EditedTestCoverage::parse("yes"), None);
}
