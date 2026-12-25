use super::note;
use serde_json::{Value, json};

fn report(limitations: Value) -> Value {
    json!({ "analysis_outcome": {
        "analysis_complete": false,
        "outcome": { "limitations": limitations },
    }})
}

fn unsupported() -> Value {
    json!({
        "kind": "language_scope_unsupported",
        "bounded_detail": "2 changed file(s) in languages ripr does not analyze (Go: 1, Ruby: 1) were not analyzed: infra/port.go, bin/x.rb",
    })
}

fn python_off() -> Value {
    json!({
        "kind": "language_adapter_unavailable",
        "bounded_detail": "python changed 1 file(s), but the preview adapter was not enabled or available",
    })
}

#[test]
fn files_in_other_languages_are_named_with_what_to_do() {
    assert_eq!(
        note(&report(json!([python_off(), unsupported()]))).as_deref(),
        Some(
            "RIPR did not read every file this pull request changes: Python is not turned on (add `python` to `enabled` under `[languages]` in `ripr.toml`); it does not analyze some of their languages (Go: 1, Ruby: 1). Check those files with their own tests; this is not a clean result for them."
        )
    );
}

#[test]
fn javascript_files_name_the_setting_that_reads_them() {
    let off = json!({
        "kind": "language_adapter_unavailable",
        "bounded_detail": "javascript changed 1 JavaScript file(s), but the TypeScript/JavaScript preview adapter was not enabled or available",
    });
    let text = note(&report(json!([off]))).unwrap_or_default();
    assert!(
        text.contains("JavaScript is not turned on (add `typescript`"),
        "{text}"
    );
}

/// One stopped part is enough to keep the general "did not complete" note.
#[test]
fn any_other_reason_keeps_the_general_note() {
    let stopped = json!({ "kind": "diff_scope_oversized", "bounded_detail": "stopped" });
    let skipped_links = json!({
        "kind": "language_scope_unsupported",
        "bounded_detail": "typescript_workspace_links_skipped: 1 symlink/junction entry was not followed",
    });
    for limitations in [
        json!([]),
        json!([stopped, unsupported()]),
        json!([skipped_links]),
        json!([{ "kind": "language_scope_unsupported" }]),
        Value::Null,
    ] {
        assert_eq!(note(&report(limitations.clone())), None, "{limitations}");
    }
    assert_eq!(note(&json!({})), None);
}
