#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{class_buckets, counts_line, listed_clause};

#[test]
fn only_non_zero_buckets_are_named_in_order() {
    let buckets = [
        (0, "appear noticed by tests", String::new()),
        (12, "partly noticed", " (2 unconfirmed)".to_string()),
        (0, "no test path", String::new()),
        (3, "unclear", String::new()),
    ];
    assert_eq!(
        class_buckets(&buckets),
        ": 12 partly noticed (2 unconfirmed), 3 unclear"
    );
    assert_eq!(
        class_buckets(&[(0, "partly noticed", String::new())]),
        "",
        "a run with every finding suppressed names no bucket"
    );
}

/// The found and suppressed counts disappear only when they repeat the
/// behavior count and nothing was suppressed.
#[test]
fn the_listed_clause_prints_when_it_adds_a_number() {
    assert_eq!(listed_clause(4, 4, 0, false), "");
    assert_eq!(
        listed_clause(4, 3, 1, false),
        ". 3 found, 1 suppressed by your settings"
    );
    assert_eq!(
        listed_clause(4, 3, 0, false),
        ". 3 found, 0 suppressed by your settings"
    );
    assert_eq!(listed_clause(4, 4, 0, true), ". No test gap");
    assert_eq!(
        listed_clause(4, 3, 1, true),
        ". No test gap: 3 listed, 1 suppressed by your settings"
    );
}

#[test]
fn counts_name_candidate_lines_only_when_the_summary_does_not() {
    assert_eq!(
        counts_line(1, 2, 1, 1),
        "  Counts: 1 changed file, 2 changed lines\n"
    );
    assert_eq!(
        counts_line(2, 1, 1, 3),
        "  Counts: 2 changed files, 1 changed line\n"
    );
    assert_eq!(
        counts_line(2, 40, 9, 3),
        "  Counts: 2 changed files, 40 changed lines, 9 candidate lines\n"
    );
    assert_eq!(
        counts_line(1, 14, 0, 0),
        "  Counts: 1 changed file, 14 changed lines, 0 candidate lines\n"
    );
}
