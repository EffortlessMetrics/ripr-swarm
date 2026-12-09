#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "build_commit_record_tests"))]
use super::*;

#[test]
fn the_publish_stage_marker_name_is_the_one_the_stage_writes() {
    // `xtask/src/publish_stage.rs` writes this file name and the package
    // `include` list carries it; a rename must change all three.
    assert_eq!(PUBLISH_STAGE_MARKER, ".ripr-publish-stage");
}

#[test]
fn a_publish_stage_marker_naming_the_commit_clears_only_that_dirty_flag() {
    let sha = || SHA.to_string();
    let marker = format!("{SHA}\n");
    assert_eq!(
        publish_stage_identity(sha(), true, Some(&marker)),
        (sha(), false)
    );
    // Surrounding whitespace is ignored.
    assert_eq!(
        publish_stage_identity(sha(), true, Some(&format!("  {SHA}\r\n"))),
        (sha(), false)
    );
    // No marker, a marker for another commit, or an empty marker: dirty.
    let other = "0".repeat(40);
    for marker in [None, Some(other.as_str()), Some("")] {
        assert_eq!(publish_stage_identity(sha(), true, marker), (sha(), true));
    }
    // A clean record stays clean with or without a marker.
    assert_eq!(publish_stage_identity(sha(), false, None), (sha(), false));
    assert_eq!(
        publish_stage_identity(sha(), false, Some(&marker)),
        (sha(), false)
    );
}

const SHA: &str = "e4da2d4a0c1b2d3e4f5a6b7c8d9e0f1a2b3c4d5e";

#[test]
fn cargo_vcs_info_yields_clean_commit() {
    let text = format!(
        "{{\n  \"git\": {{\n    \"sha1\": \"{SHA}\"\n  }},\n  \"path_in_vcs\": \"crates/ripr\"\n}}"
    );
    assert_eq!(parse_cargo_vcs_info(&text), Some((SHA.to_string(), false)));
}

#[test]
fn cargo_vcs_info_carries_dirty_flag() {
    let text = format!("{{\"git\":{{\"sha1\":\"{SHA}\",\"dirty\":true}},\"path_in_vcs\":\"\"}}");
    assert_eq!(parse_cargo_vcs_info(&text), Some((SHA.to_string(), true)));
    let clean = text.replace("true", "false");
    assert_eq!(parse_cargo_vcs_info(&clean), Some((SHA.to_string(), false)));
}

#[test]
fn cargo_vcs_info_without_full_commit_is_unknown() {
    for text in [
        "",
        "{\"git\":{}}",
        "{\"git\":{\"sha1\":\"e4da2d4\"}}",
        "{\"git\":{\"sha1\":\"E4DA2D4A0C1B2D3E4F5A6B7C8D9E0F1A2B3C4D5E\"}}",
        "{\"git\":{\"sha1\":null}}",
    ] {
        assert_eq!(parse_cargo_vcs_info(text), None, "{text:?}");
    }
}

#[test]
fn full_commit_ids_are_forty_or_sixty_four_lowercase_hex() {
    assert!(is_full_commit_id(SHA));
    assert!(is_full_commit_id(&"a".repeat(64)));
    assert!(!is_full_commit_id(&SHA[..39]));
    assert!(!is_full_commit_id(&format!("{SHA}0")));
    assert!(!is_full_commit_id(&SHA.replace('e', "g")));
}
