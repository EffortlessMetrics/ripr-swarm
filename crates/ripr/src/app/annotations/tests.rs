#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use std::path::PathBuf;

fn unique_temp_dir(label: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock failed: {err}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-annotations-test-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir {}: {err}", dir.display()))?;
    Ok(dir)
}

fn options() -> AnnotationOptions {
    AnnotationOptions {
        comments: "comments.json".to_string(),
        out: "annotations.txt".to_string(),
        check: false,
        comments_explicit: false,
    }
}

#[test]
fn annotation_escapes_data_and_property_contracts() -> Result<(), String> {
    // Shared wire authority (#4065): the message keeps comma/colon
    // literal (data decoding), while the raw comments.json path takes
    // the full property encoding — including `%`, which unlike the
    // raw-check renderer is NOT pre-encoded here.
    let item: Value = serde_json::from_str(
        r#"{
                "placement": {"path": "src/a,b:c%d.rs", "line": 7, "mode": "exact_seam_line"},
                "severity": "warning",
                "kind": "focused_test",
                "reason": "Check Result::Err from assert_eq!(actual, expected)",
                "suggested_test": {"intent": "cover 100%"}
            }"#,
    )
    .map_err(|err| format!("fixture must parse: {err}"))?;
    let annotation = annotation_from_comment(&item)?;
    if annotation
        != "::warning file=src/a%2Cb%3Ac%25d.rs,line=7,title=ripr warning focused_test::Check Result::Err from assert_eq!(actual, expected) Suggested test: cover 100%25"
    {
        return Err(format!("wire encoding mismatch: {annotation}"));
    }
    Ok(())
}

/// #14303: `ripr annotations` names a displaced card's gap line, the
/// same prefix the workflow annotations print; exact cards are unchanged.
#[test]
fn a_displaced_card_annotation_names_the_gap_line() -> Result<(), String> {
    let card = |mode: &str| -> Result<Value, String> {
        serde_json::from_str(&format!(
            r#"{{
                    "placement": {{"path": "src/p.rs", "line": 3, "mode": "{mode}"}},
                    "source_location": {{"line": 5}},
                    "seam": {{"line": 5, "expression": "total_cents >= 5_000"}},
                    "severity": "warning",
                    "kind": "predicate_boundary",
                    "reason": "Missing 5_000."
                }}"#
        ))
        .map_err(|err| format!("fixture must parse: {err}"))
    };
    assert_eq!(
        annotation_from_comment(&card("owner_function_changed_line")?)?,
        "::warning file=src/p.rs,line=3,title=ripr warning predicate_boundary::Gap at line 5 (`total_cents >= 5_000`) of this function: Missing 5_000."
    );
    assert_eq!(
        annotation_from_comment(&card("exact_seam_line")?)?,
        "::warning file=src/p.rs,line=3,title=ripr warning predicate_boundary::Missing 5_000."
    );
    Ok(())
}

#[test]
fn render_missing_comments_file_is_optional_state() -> Result<(), String> {
    let dir = unique_temp_dir("missing")?;
    let rendered = render_annotations(&dir, &options())?;
    assert!(rendered.comments_missing);
    assert!(rendered.text.is_empty());
    Ok(())
}

#[test]
fn render_valid_comments_file_emits_annotations() -> Result<(), String> {
    let dir = unique_temp_dir("valid")?;
    std::fs::write(
        dir.join("comments.json"),
        r#"{"comments":[{"placement":{"path":"src/lib.rs","line":3,"mode":"exact_seam_line"},"severity":"advisory","kind":"focused_test","reason":"Pin: Result::Err, not Ok(100%).","suggested_test":{"intent":"assert_eq!(actual, expected)"}}]}"#,
    )
    .map_err(|err| format!("write comments.json: {err}"))?;
    let rendered = render_annotations(&dir, &options())?;
    assert!(!rendered.comments_missing);
    assert_eq!(
        rendered.text,
        concat!(
            "::warning file=src/lib.rs,line=3,title=ripr advisory focused_test::",
            "Pin: Result::Err, not Ok(100%25).",
            " Suggested test: assert_eq!(actual, expected)\n"
        )
    );
    Ok(())
}

#[test]
fn render_directory_as_comments_path_is_an_explicit_error() -> Result<(), String> {
    // Portable non-NotFound read failure (EISDIR): must not collapse into
    // the optional-missing state or an empty comment set.
    let dir = unique_temp_dir("directory")?;
    std::fs::create_dir_all(dir.join("comments.json"))
        .map_err(|err| format!("mkdir comments.json: {err}"))?;
    match render_annotations(&dir, &options()) {
        Err(msg) if msg.contains("failed to read") => Ok(()),
        other => Err(format!("expected explicit read error, got {other:?}")),
    }
}

#[test]
fn render_invalid_utf8_is_an_explicit_error() -> Result<(), String> {
    let dir = unique_temp_dir("utf8")?;
    // A lone 0xFF is not UTF-8, and without its 0xFE partner it is not a
    // UTF-16 byte-order mark either (#15936 decodes marked UTF-16).
    std::fs::write(dir.join("comments.json"), [0xff, 0x00, 0x01])
        .map_err(|err| format!("write comments.json: {err}"))?;
    match render_annotations(&dir, &options()) {
        Err(msg) if msg.contains("failed to read") => Ok(()),
        other => Err(format!("expected explicit read error, got {other:?}")),
    }
}

#[test]
fn production_loader_has_no_exists_pre_check() -> Result<(), String> {
    // issue #1958: one direct read determines file presence — a separate
    // existence decision is the removed TOCTOU-shaped pattern. This is a
    // source scan, not a behavioral proof (behavior is identical by
    // design for every portable input class): it covers the realistic
    // re-introduction spellings, and the behavioral pins are the
    // directory-as-path and invalid-UTF-8 tests above.
    let source = include_str!("../annotations.rs");
    // Needles split so this test's own source does not satisfy the search.
    let needles = [
        ["comments_path.", "exists()"].concat(),
        ["comments_path.", "try_exists()"].concat(),
        ["metadata(&comments", "_path)"].concat(),
    ];
    for needle in needles {
        if source.contains(&needle) {
            return Err(format!(
                "render_annotations must not re-introduce an existence pre-check (`{needle}`)"
            ));
        }
    }
    Ok(())
}

#[test]
fn annotation_uses_distinct_property_and_message_encoding() -> Result<(), String> {
    let item = serde_json::json!({
        "placement": {
            "path": "src/pricing,edge:100%.rs",
            "line": 42,
            "mode": "exact_seam_line"
        },
        "severity": "medium",
        "kind": "focused:test,case",
        "reason": "Pin: Result::Err, not Ok(100%).",
        "suggested_test": { "intent": "assert_eq!(actual, expected)" }
    });
    let annotation = annotation_from_comment(&item)?;
    assert_eq!(
        annotation,
        concat!(
            "::warning file=src/pricing%2Cedge%3A100%25.rs,line=42,",
            "title=ripr medium focused%3Atest%2Ccase::",
            "Pin: Result::Err, not Ok(100%25).",
            " Suggested test: assert_eq!(actual, expected)"
        )
    );
    Ok(())
}

#[test]
fn annotation_omits_placement_for_control_character_paths() -> Result<(), String> {
    // #6309: a property cannot carry ESC/bidi, so the placement is dropped
    // and the escaped location leads the message.
    let item = serde_json::json!({
        "placement": {
            "path": "src/a\u{1b}[2Jb\u{202e}.rs",
            "line": 7,
            "mode": "same_file_changed_line"
        },
        "kind": "focused_test",
        "reason": "Pin the value"
    });
    let annotation = annotation_from_comment(&item)?;
    assert_eq!(
        annotation,
        concat!(
            "::warning title=ripr advisory focused_test::",
            "Location (file name has control characters, so not placed): ",
            "src/a\\u{1b}[2Jb\\u{202e}.rs:7. Pin the value"
        )
    );
    Ok(())
}

#[test]
fn annotation_preserves_literal_escapes_and_encodes_line_breaks() -> Result<(), String> {
    let item = serde_json::json!({
        "placement": {
            "path": "src/é,%0A\r\n.rs",
            "line": 7,
            "mode": "same_file_changed_line"
        },
        "kind": "focused\r\ntest",
        "reason": "literal %0A %0D %2C %3A %25\r\nnext: é, ok",
        "suggested_test": { "intent": "assert_eq!(a,\nb)" }
    });
    let annotation = annotation_from_comment(&item)?;
    assert_eq!(
        annotation,
        concat!(
            "::warning file=src/é%2C%250A%0D%0A.rs,line=7,",
            "title=ripr advisory focused%0D%0Atest::",
            "literal %250A %250D %252C %253A %2525%0D%0Anext: é, ok",
            " Suggested test: assert_eq!(a,%0Ab)"
        )
    );
    assert_eq!(annotation.lines().count(), 1);
    assert!(!annotation.contains('\r'));
    Ok(())
}
