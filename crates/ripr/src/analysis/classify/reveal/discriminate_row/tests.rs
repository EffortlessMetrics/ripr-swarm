//! Which rows are settled or candidates, for every shape of tie (#13453).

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
fn read(rows: &[(&str, u8, bool, bool)], winning: u8) -> (Option<String>, Vec<String>) {
    let mut read = DiscriminateRow::default();
    for (name, rank, separates, confirmed) in rows {
        read.read(*rank, *separates, *confirmed, || row(name));
    }
    let (settled, candidates) = read.at(winning);
    (
        settled.map(|identity| identity.name),
        candidates
            .into_iter()
            .map(|identity| identity.name)
            .collect(),
    )
}

#[test]
fn a_confirmed_row_is_only_a_candidate_even_when_it_is_alone() {
    let rows = [
        ("w", 1, false, true),
        ("a", 3, false, true),
        ("x", 2, false, true),
    ];
    assert_eq!(read(&rows, 3), (None, vec!["a".to_string()]));
}

#[test]
fn a_row_that_separates_the_versions_is_settled_in_either_order() {
    let first = [("hit", 3, true, true), ("same", 3, false, true)];
    let last = [("same", 3, false, true), ("hit", 3, true, true)];
    for rows in [first, last] {
        assert_eq!(
            read(&rows, 3),
            (Some("hit".to_string()), vec!["same".to_string()])
        );
    }
}

#[test]
fn unconfirmed_rows_and_rows_of_another_strength_are_left_out() {
    assert_eq!(read(&[("a", 3, false, false)], 3), (None, Vec::new()));
    // The stage took its strength from a row that is not confirmed.
    let outranked = [("a", 2, true, true), ("b", 3, false, false)];
    assert_eq!(read(&outranked, 3), (None, Vec::new()));
}
