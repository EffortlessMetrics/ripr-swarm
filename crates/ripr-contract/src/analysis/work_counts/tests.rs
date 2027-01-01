use super::*;

#[test]
fn counts_only_grow_and_serialize_every_field() -> Result<(), serde_json::Error> {
    let before = WorkCounts::observe();
    record_rust_file_parse();
    record_evidence_seams_evaluated(3);
    record_compact_evidence_seam_evaluated();
    record_repo_seam_limit_fact(12, true);
    record_process_text_memo_hit();
    record_process_assertion_reading_hit();
    record_rust_syntax_parse();
    record_rust_text_read(7);
    #[cfg(feature = "lang-typescript")]
    {
        record_typescript_parse_job();
        record_typescript_parse_worker_started();
    }
    #[cfg(feature = "lang-python")]
    {
        record_python_module_parse();
        record_python_text_read(11);
    }
    let after = WorkCounts::observe();
    assert!(after.evidence_seams_evaluated >= before.evidence_seams_evaluated + 3);
    assert!(after.compact_evidence_seams_evaluated > before.compact_evidence_seams_evaluated);
    assert!(after.repo_seam_cuts_lifted > before.repo_seam_cuts_lifted);
    assert!(after.repo_seam_total_max >= 12);
    assert!(after.process_text_memo_hits > before.process_text_memo_hits);
    assert!(after.process_assertion_reading_hits > before.process_assertion_reading_hits);
    // Other tests may parse concurrently, so each count grew by at least one.
    assert!(after.rust_file_parses > before.rust_file_parses);
    assert!(after.rust_syntax_parses > before.rust_syntax_parses);
    assert!(after.rust_text_bytes_read >= before.rust_text_bytes_read + 7);
    #[cfg(feature = "lang-typescript")]
    {
        assert!(after.typescript_parse_jobs > before.typescript_parse_jobs);
        assert!(after.typescript_parse_workers_started > before.typescript_parse_workers_started);
    }
    #[cfg(feature = "lang-python")]
    {
        assert!(after.python_module_parses > before.python_module_parses);
        assert!(after.python_text_bytes_read >= before.python_text_bytes_read + 11);
    }
    let body: serde_json::Value = serde_json::from_str(&after.body())?;
    for key in [
        "rust_file_parses",
        "rust_syntax_parses",
        "rust_text_bytes_read",
        "typescript_parse_jobs",
        "typescript_parse_workers_started",
        "python_module_parses",
        "python_text_bytes_read",
        "evidence_seams_evaluated",
        "compact_evidence_seams_evaluated",
        "repo_seam_cuts_lifted",
        "repo_seam_total_max",
        "process_text_memo_hits",
        "process_assertion_reading_hits",
    ] {
        assert!(body[key].is_u64(), "{key} missing from {body}");
    }
    assert_eq!(body["schema_version"], WORK_COUNTS_SCHEMA_VERSION);
    Ok(())
}
