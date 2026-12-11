use super::*;

#[test]
fn counts_only_grow_and_serialize_every_field() -> Result<(), serde_json::Error> {
    let before = WorkCounts::observe();
    record_rust_file_parse();
    record_rust_syntax_parse();
    #[cfg(feature = "lang-typescript")]
    {
        record_typescript_parse_job();
        record_typescript_parse_worker_started();
    }
    #[cfg(feature = "lang-python")]
    record_python_module_parse();
    let after = WorkCounts::observe();
    // Other tests may parse concurrently, so each count grew by at least one.
    assert!(after.rust_file_parses > before.rust_file_parses);
    assert!(after.rust_syntax_parses > before.rust_syntax_parses);
    #[cfg(feature = "lang-typescript")]
    {
        assert!(after.typescript_parse_jobs > before.typescript_parse_jobs);
        assert!(after.typescript_parse_workers_started > before.typescript_parse_workers_started);
    }
    #[cfg(feature = "lang-python")]
    assert!(after.python_module_parses > before.python_module_parses);
    let body: serde_json::Value = serde_json::from_str(&after.body())?;
    for key in [
        "rust_file_parses",
        "rust_syntax_parses",
        "typescript_parse_jobs",
        "typescript_parse_workers_started",
        "python_module_parses",
        "evidence_seams_evaluated",
    ] {
        assert!(body[key].is_u64(), "{key} missing from {body}");
    }
    assert_eq!(body["schema_version"], WORK_COUNTS_SCHEMA_VERSION);
    Ok(())
}

/// #18584: the evidence counter and the repo-wide seam-limit fact are part of
/// the same receipt, so a reader can bound one refresh's evidence work
/// against the repository it ran in.
#[test]
fn the_receipt_carries_the_evidence_count_and_the_repo_seam_limit_fact() -> Result<(), String> {
    let before = WorkCounts::observe();
    record_evidence_seams_evaluated(3);
    record_repo_seam_limit(10_412, true);
    let after = WorkCounts::observe();
    assert!(
        after.evidence_seams_evaluated >= before.evidence_seams_evaluated + 3,
        "the evidence count did not grow: {} -> {}",
        before.evidence_seams_evaluated,
        after.evidence_seams_evaluated
    );
    assert_eq!(after.repo_seams_total, Some(10_412));
    assert_eq!(after.repo_seam_default_cut_lifted, Some(true));
    let body: serde_json::Value = serde_json::from_str(&after.body())
        .map_err(|error| format!("the receipt body is not JSON: {error}"))?;
    assert_eq!(body["repo_seams_total"], 10_412);
    assert_eq!(body["repo_seam_default_cut_lifted"], true);
    Ok(())
}
