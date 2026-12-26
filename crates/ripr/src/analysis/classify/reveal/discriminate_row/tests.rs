//! Which rows are candidates, for every shape of tie (#13453).

use super::*;

fn row(name: &str) -> RelatedTestRowIdentity {
    RelatedTestRowIdentity {
        name: name.to_string(),
        file: "tests/t.rs".into(),
        line: 1,
        oracle: Some(format!("assert_eq!({name}(), 1);")),
    }
}

/// Each row is `(name, rank, confirmed)`.
fn read(rows: &[(&str, u8, bool)], winning: u8) -> Vec<String> {
    let mut read = DiscriminateRow::default();
    for (name, rank, confirmed) in rows {
        read.read(*rank, *confirmed, || row(name));
    }
    read.at(winning)
        .into_iter()
        .map(|identity| identity.name)
        .collect()
}

#[test]
fn every_confirmed_row_at_the_winning_strength_is_a_candidate_in_file_order() {
    let rows = [("w", 1, true), ("a", 3, true), ("x", 2, true)];
    assert_eq!(read(&rows, 3), ["a"]);
    let tie = [("b", 3, true), ("w", 1, true), ("a", 3, true)];
    assert_eq!(read(&tie, 3), ["b", "a"]);
}

#[test]
fn unconfirmed_rows_and_rows_of_another_strength_are_left_out() {
    assert!(read(&[("a", 3, false)], 3).is_empty());
    // The stage took its strength from a row that is not confirmed.
    assert!(read(&[("a", 2, true), ("b", 3, false)], 3).is_empty());
}
