#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

#[test]
fn parse_supports_paths_and_check() -> Result<(), String> {
    let parsed = parse_options(&[
        "--comments".to_string(),
        "comments.json".to_string(),
        "--out".to_string(),
        "annotations.txt".to_string(),
        "--check".to_string(),
    ])?;
    assert_eq!(parsed.comments, "comments.json");
    assert_eq!(parsed.out, "annotations.txt");
    assert!(parsed.check);
    match parse_options(&["--comments".to_string(), "".to_string()]) {
        Err(msg) if msg.contains("non-empty") => Ok(()),
        other => Err(format!("expected non-empty error, got {other:?}")),
    }
}

#[test]
fn parse_rejects_unknown_arg() -> Result<(), String> {
    match parse_options(&["--bogus".to_string()]) {
        Err(msg) if msg.contains("--bogus") => Ok(()),
        other => Err(format!("expected unknown-arg error, got {other:?}")),
    }
}
