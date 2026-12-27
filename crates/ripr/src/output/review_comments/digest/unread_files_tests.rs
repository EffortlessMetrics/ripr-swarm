use super::note;
use crate::analysis::PreviewLanguageAdvisory;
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

/// The limitation the pipeline writes for a switched-off preview language.
fn off(language: &str, files: usize, javascript: usize) -> Value {
    let advisory = PreviewLanguageAdvisory {
        language: language.to_string(),
        file_count: files,
        sample_paths: Vec::new(),
        changed_paths: Vec::new(),
        javascript_file_count: javascript,
        enabled: false,
        nested_packages: Vec::new(),
    };
    json!({
        "kind": "language_adapter_unavailable",
        "bounded_detail": advisory.unavailable_adapter_detail(),
        "recovery": { "detail": "Enable the preview adapter and re-run the analysis." },
    })
}

#[test]
fn files_in_other_languages_are_named_with_what_to_do() {
    assert_eq!(
        note(&report(json!([off("python", 1, 0), unsupported()]))).as_deref(),
        Some(
            "RIPR did not read every file this pull request changes: Python is not turned on (add `python` to `enabled` under `[languages]` in `ripr.toml`); it does not analyze some of their languages (Go: 1, Ruby: 1). Check those files with their own tests; this is not a clean result for them."
        )
    );
}

#[test]
fn each_switched_off_language_names_the_setting_that_reads_it() {
    for (limitation, expected) in [
        (
            off("typescript", 2, 0),
            "TypeScript is not turned on (add `typescript`",
        ),
        (
            off("typescript", 1, 1),
            "JavaScript is not turned on (add `typescript`",
        ),
        (
            off("typescript", 2, 1),
            "TypeScript/JavaScript is not turned on (add `typescript`",
        ),
    ] {
        let text = note(&report(json!([limitation]))).unwrap_or_default();
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

/// `ripr.toml` cannot turn on an adapter this binary was built without.
#[test]
fn an_adapter_missing_from_the_binary_keeps_the_general_note() {
    let mut missing = off("python", 1, 0);
    missing["recovery"]["detail"] = json!("Install a ripr build with the Python adapter.");
    assert_eq!(note(&report(json!([missing]))), None);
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
