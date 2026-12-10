use super::*;

#[test]
fn canonical_gap_id_round_trips_hash_and_readable_forms() -> Result<(), String> {
    let hash = CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967")
        .map_err(|error| error.to_string())?;
    assert_eq!(hash.as_str(), "gap:67f9714ba37b3967");
    let readable = CanonicalItemId::from_canonical_gap_id(
        "gap:rust:src/lib.rs:demo:return_value:return_value:x",
    )
    .map_err(|error| error.to_string())?;
    assert!(readable.as_str().starts_with("gap:rust:"));
    Ok(())
}

#[test]
fn gap_id_alias_accepts_only_matching_gap_class() -> Result<(), String> {
    let id = CanonicalItemId::from_gap_id_alias("gap:0102030405060708")
        .map_err(|error| error.to_string())?;
    assert_eq!(id.as_str(), "gap:0102030405060708");
    Ok(())
}

#[test]
fn probe_and_action_ids_reject_as_canonical_item() -> Result<(), String> {
    match CanonicalItemId::from_canonical_gap_id("probe:demo") {
        Err(_) => {}
        Ok(value) => {
            return Err(format!("expected parse failure, got {value:?}"));
        }
    }
    match CanonicalItemId::from_gap_id_alias("action:demo") {
        Err(_) => {}
        Ok(value) => {
            return Err(format!("expected parse failure, got {value:?}"));
        }
    }
    match CanonicalItemId::from_canonical_gap_id("seam:demo") {
        Err(_) => {}
        Ok(value) => {
            return Err(format!("expected failure, got {value:?}"));
        }
    }
    Ok(())
}

#[test]
fn formatting_only_changes_do_not_change_parsed_identity() -> Result<(), String> {
    let first = CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967")
        .map_err(|error| error.to_string())?;
    let second = CanonicalItemId::from_canonical_gap_id(" gap:67f9714ba37b3967 ")
        .map_err(|error| error.to_string())?;
    assert_eq!(first, second);
    Ok(())
}

#[test]
fn content_hash_gap_needs_exactly_sixteen_hex_digits() {
    for refused in [
        "gap:67f9714ba37b396",
        "gap:67f9714ba37b39670",
        "gap:67f9714ba37b396g",
        "gap:",
    ] {
        assert_eq!(
            CanonicalItemId::from_canonical_gap_id(refused),
            Err(CanonicalItemParseError::WrongClass {
                value: refused.to_string(),
                expected: "canonical_gap_id",
            }),
            "{refused:?}"
        );
    }
}

#[test]
fn content_hash_gap_accepts_either_hex_case_and_keeps_the_spelling() {
    for accepted in ["gap:67f9714ba37b3967", "gap:67F9714BA37B3967"] {
        assert_eq!(
            CanonicalItemId::from_canonical_gap_id(accepted).map(|id| id.0),
            Ok(accepted.to_string()),
            "{accepted:?}"
        );
    }
    assert_ne!(
        CanonicalItemId::from_canonical_gap_id("gap:67F9714BA37B3967"),
        CanonicalItemId::from_canonical_gap_id("gap:67f9714ba37b3967"),
    );
}

#[test]
fn parse_errors_name_the_refused_value_and_the_field() {
    let wrong = CanonicalItemId::from_gap_id_alias(" probe:rust:x ")
        .err()
        .map(|error| error.to_string());
    assert_eq!(
        wrong.as_deref(),
        Some("value `probe:rust:x` is not a gap_id alias; canonical items use `gap:` ids")
    );
    let empty = CanonicalItemId::from_canonical_gap_id("  ")
        .err()
        .map(|error| error.to_string());
    assert_eq!(
        empty.as_deref(),
        Some("canonical item id must not be empty")
    );
}
