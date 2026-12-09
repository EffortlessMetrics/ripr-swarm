#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn parser_preserves_source_kind_and_records_path() -> Result<(), String> {
    let source = parse_gap_record_source_with_provenance_json(
        r#"{
                "root": ".",
                "generated_at": "test",
                "inputs": {
                    "source_kind": "repo_exposure",
                    "records": "target/ripr/reports/repo-exposure.json"
                },
                "records": []
            }"#,
    )?;
    assert_eq!(source.source_kind.as_deref(), Some("repo_exposure"));
    assert_eq!(
        source.records_path.as_deref(),
        Some("target/ripr/reports/repo-exposure.json")
    );
    assert_eq!(source.source_identity_error, None);
    Ok(())
}

#[test]
fn legacy_ledger_keeps_missing_provenance_explicit() -> Result<(), String> {
    let source = parse_gap_record_source_with_provenance_json(r#"{"root":".","records":[]}"#)?;
    assert_eq!(source.source_kind, None);
    assert_eq!(source.records_path, None);
    assert!(
        source
            .source_identity_error
            .as_deref()
            .is_some_and(|reason| reason.contains("missing producer provenance"))
    );
    Ok(())
}
