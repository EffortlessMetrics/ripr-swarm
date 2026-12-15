#![cfg(not(ripr_lib_test_skip = "analysis::work_counts"))]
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
    ] {
        assert!(body[key].is_u64(), "{key} missing from {body}");
    }
    assert_eq!(body["schema_version"], WORK_COUNTS_SCHEMA_VERSION);
    Ok(())
}
