#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;
use crate::config::RiprConfig;

#[test]
fn missing_handoff_field_selects_recompute_with_check_output() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-handoff-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let check_path = dir.join("check.json");
    std::fs::write(&check_path, br#"{"schema_version":"0.1","tool":"ripr"}"#)
        .map_err(|err| err.to_string())?;
    let decision = resolve_review_guidance_prepared_workspace(
        Some(check_path.as_path()),
        dir.as_path(),
        "base",
        "HEAD",
        &RiprConfig::default(),
        None,
    )?;
    assert!(matches!(
        decision,
        ReviewGuidancePreparedWorkspace::Recompute {
            reason: "missing_analysis_index_handoff"
        }
    ));
    assert!(took_index_recompute_compatibility_route(
        &decision,
        Some(check_path.as_path())
    ));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn recompute_disclosure_requires_observed_rust_sources() {
    use crate::analysis::ScopedClassifiedSeamInventory;
    use crate::analysis::seam_cache::{FileFactCacheStats, RepoSeamCacheKey};

    let fast_path_inventory = ScopedClassifiedSeamInventory {
        classified: Vec::new(),
        classified_seams_considered: 0,
        file_fact_cache: FileFactCacheStats::zero_work(),
        workspace_cache_key: RepoSeamCacheKey {
            schema_version: String::new(),
            analyzer_version: String::new(),
            workspace_root_hash: String::new(),
            files_content_hash: String::new(),
            cfg_features_hash: String::new(),
            config_hash: String::new(),
            test_intent_hash: String::new(),
            suppressions_hash: String::new(),
            workspace_manifests_hash: String::new(),
            lockfile_hash: String::new(),
            toolchain_hash: String::new(),
            seam_limit_key: String::new(),
        },
        total_rust_files: 0,
        total_production_files: 0,
        scoped_production_files: Vec::new(),
        changed_production_files: Vec::new(),
        parser_declined_files: Vec::new(),
        immediate_caller_files: Vec::new(),
        unevaluated_seams: 0,
        absent_changed_files: Vec::new(),
        repo_seam_limit: None,
        consumed_sources: Default::default(),
        evidence_limitations: Vec::new(),
    };
    assert!(
        !should_record_index_recompute_compatibility(true, &fast_path_inventory),
        "no-impact-style inventory must not trigger rebuild disclosure"
    );
}
