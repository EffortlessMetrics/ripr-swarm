#![cfg(not(ripr_lib_test_skip = "output"))]
use super::named_by_the_action;
use crate::domain::Finding;
use crate::output::human::tests::sample_finding;
use std::path::PathBuf;

fn finding(rows: &[(&str, usize, &str)], sample: Option<&str>) -> Finding {
    let mut finding = sample_finding();
    let row = finding.related_tests.remove(0);
    for (file, line, name) in rows {
        let mut test = row.clone();
        test.file = PathBuf::from(file);
        test.line = *line;
        test.name = (*name).to_string();
        finding.related_tests.push(test);
    }
    finding.evidence.extend(sample.map(|location| {
        format!(
            "typescript_limitation_sample: typescript_dynamic_assertion_unresolved at {location}"
        )
    }));
    finding
}

fn named(finding: &Finding) -> Option<&str> {
    named_by_the_action(finding).map(|test| test.name.as_str())
}

#[test]
fn the_row_holding_the_named_assertion_is_shown() {
    let rows = [
        ("test/defu.test.ts", 10, "first"),
        ("test/other.test.ts", 44, "other file"),
        ("test/defu.test.ts", 60, "later"),
        ("test/defu.test.ts", 42, "holds it"),
    ];
    let at = |sample| finding(&rows, sample);
    assert_eq!(named(&at(Some("test/defu.test.ts:46"))), Some("holds it"));
    assert_eq!(named(&at(Some("test/defu.test.ts:10"))), Some("first"));
}

#[test]
fn no_row_is_named_without_a_matching_location() {
    let rows = [("test/defu.test.ts", 10, "first")];
    for sample in [
        None,
        Some("test/defu.test.ts:9"),
        Some("test/gone.test.ts:46"),
    ] {
        assert_eq!(named(&finding(&rows, sample)), None, "{sample:?}");
    }
}
