#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
//! Which row the stage names, for every shape of tie (#13453).

use super::*;

fn row(name: &str) -> RelatedTestRowIdentity {
    RelatedTestRowIdentity {
        name: name.to_string(),
        file: "tests/t.rs".into(),
        line: 1,
        oracle: Some(format!("assert_eq!({name}(), 1);")),
    }
}

/// Each row is `(name, rank, separates, confirmed)`.
fn chosen(rows: &[(&str, u8, bool, bool)], winning: u8) -> Option<String> {
    let mut read = DiscriminateRow::default();
    for (name, rank, separates, confirmed) in rows {
        read.read(*rank, *separates, *confirmed, || row(name));
    }
    read.established(winning).map(|identity| identity.name)
}

#[test]
fn one_confirmed_row_at_the_winning_strength_is_named() {
    assert_eq!(chosen(&[("a", 3, false, true)], 3).as_deref(), Some("a"));
    // Weaker rows around it do not compete.
    let rows = [
        ("w", 1, false, true),
        ("a", 3, false, true),
        ("x", 2, false, true),
    ];
    assert_eq!(chosen(&rows, 3).as_deref(), Some("a"));
    // The same assertion read twice is one row.
    let twice = [("a", 3, false, true), ("a", 3, false, true)];
    assert_eq!(chosen(&twice, 3).as_deref(), Some("a"));
}

#[test]
fn a_tie_or_an_unconfirmed_row_names_nothing_in_either_order() {
    assert_eq!(chosen(&[("a", 3, false, false)], 3), None);
    for (one, other) in [("a", "b"), ("b", "a")] {
        let tie = [(one, 3, false, true), (other, 3, false, true)];
        assert_eq!(chosen(&tie, 3), None, "{one} before {other}");
    }
    // The stage's strength came from a row that is not confirmed.
    let outranked = [("a", 2, false, true), ("b", 3, false, false)];
    assert_eq!(chosen(&outranked, 3), None);
    assert_eq!(chosen(&[], 3), None);
}

#[test]
fn an_unconfirmed_row_does_not_compete_with_the_confirmed_one() {
    let first = [("seen", 3, false, true), ("unsure", 3, false, false)];
    let last = [("unsure", 3, false, false), ("seen", 3, false, true)];
    assert_eq!(chosen(&first, 3).as_deref(), Some("seen"));
    assert_eq!(chosen(&last, 3).as_deref(), Some("seen"));
}

#[test]
fn a_row_that_separates_the_versions_settles_a_tie_in_either_order() {
    let first = [("hit", 3, true, true), ("same", 3, false, true)];
    let last = [("same", 3, false, true), ("hit", 3, true, true)];
    assert_eq!(chosen(&first, 3).as_deref(), Some("hit"));
    assert_eq!(chosen(&last, 3).as_deref(), Some("hit"));
}

#[test]
fn a_reading_from_another_strength_names_nothing() {
    // The stage took its strength from a row this reader did not see.
    assert_eq!(chosen(&[("a", 2, true, true)], 3), None);
}
