use super::*;

const PLAIN: &str = r#"        {"stage":"reach","state":"yes","confidence":"medium"},"#;
const NAMED: &str = r#"        {"stage":"reach","state":"yes","confidence":"medium","tests":[{"role":"establishing","related_test_index":0}]},"#;

/// Whether the gate would accept `actual` for `expected`.
fn accepted(expected: &str, actual: &str) -> bool {
    drop_unpinned_stage_tests(expected, actual) == expected
}

#[test]
fn a_golden_without_the_field_accepts_a_row_that_gained_it() {
    assert!(accepted(PLAIN, NAMED));
    let last = |row: &str| row.trim_end_matches(',').to_string();
    assert!(accepted(&last(PLAIN), &last(NAMED)));
    let document = |row: &str| format!("[\n{row}\n]");
    assert!(accepted(&document(PLAIN), &document(NAMED)));
}

#[test]
fn a_pinned_field_must_match() {
    assert!(accepted(NAMED, NAMED));
    assert!(!accepted(NAMED, PLAIN), "the field disappeared");
    let other = NAMED.replace("index\":0", "index\":1");
    assert!(!accepted(NAMED, &other), "another row is named");
}

#[test]
fn any_other_difference_is_still_drift() {
    let weaker = NAMED.replace("\"yes\"", "\"weak\"");
    assert!(!accepted(PLAIN, &weaker), "the state moved too");
    let empty = PLAIN.replace("},", ",\"tests\":[]},");
    assert!(!accepted(PLAIN, &empty), "an empty array is never written");
    // Another member the row gained, before or after `tests`.
    for member in [",\"extra\":[1]", ",\"extra\":{\"a\":[]}", ",\"tests\":[2]"] {
        let after = NAMED.replace("]},", &format!("]{member}}},"));
        assert!(!accepted(PLAIN, &after), "{after}");
    }
    let before = NAMED.replace(",\"tests\"", ",\"extra\":[1],\"tests\"");
    assert!(!accepted(PLAIN, &before), "{before}");
    // Brackets and quotes inside a name do not end the array.
    let quoted = NAMED.replace("establishing", "a]}\\\"b[{");
    assert!(accepted(PLAIN, &quoted), "{quoted}");
    // `tests` on something that is not a stage row.
    let name = |row: &str| row.replace("\"stage\"", "\"name\"");
    assert!(!accepted(&name(PLAIN), &name(NAMED)));
    // A row on another line does not pair up.
    assert!(!accepted(PLAIN, &format!("\n{NAMED}")));
}
