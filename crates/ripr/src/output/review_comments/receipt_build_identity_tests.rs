#![cfg(not(ripr_lib_test_skip = "output"))]

use crate::output::review_comments_receipt::{ReviewCommentsRunReceipt, is_completed_receipt};
use serde_json::json;

#[test]
fn run_receipt_deserializes_without_analyzer_version() -> Result<(), String> {
    let value = json!({
        "schema_version": "0.1",
        "status": "complete",
        "root_identity": "root",
        "base_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "head_sha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "configured_timeout_ms": 60_000,
        "last_completed_phase": "artifact_io",
        "active_phase": null,
        "completed_artifacts": ["comments.json"],
        "missing_artifacts": [],
        "reusable_cache_identity": null,
        "limitations": [],
        "non_claims": ["static review guidance is advisory evidence only"],
        "atomic_write_status": "committed"
    });
    let receipt: ReviewCommentsRunReceipt<String> = serde_json::from_value(value)
        .map_err(|err| format!("deserialize legacy receipt: {err}"))?;
    if receipt.analyzer_version.is_some() {
        return Err("legacy receipt must deserialize analyzer_version as absent".to_string());
    }
    Ok(())
}

/// Pre-#21666 completed receipts omit `analyzer_version`; they deserialize but
/// are not admitted as complete for consumers such as `ripr first-action`
/// (#21666). Gate evaluate warns separately when scope statements are untrusted.
#[test]
fn legacy_completed_receipt_without_analyzer_version_is_not_completed() -> Result<(), String> {
    let root_identity = "/data/work/ripr-checkout";
    let base_sha = "cccccccccccccccccccccccccccccccccccccccc";
    let head_sha = "dddddddddddddddddddddddddddddddddddddddd";
    let reusable_cache_identity = crate::app::review_comments_receipt::reusable_cache_identity(
        root_identity,
        base_sha,
        head_sha,
    );
    let value = json!({
        "schema_version": "0.1",
        "status": "complete",
        "root_identity": root_identity,
        "base_sha": base_sha,
        "head_sha": head_sha,
        "configured_timeout_ms": 60_000,
        "last_completed_phase": "artifact_io",
        "active_phase": null,
        "completed_artifacts": ["comments.json"],
        "missing_artifacts": [],
        "reusable_cache_identity": reusable_cache_identity,
        "limitations": [],
        "non_claims": ["static review guidance is advisory evidence only"],
        "atomic_write_status": "committed"
    });
    if is_completed_receipt(&value) {
        return Err(format!(
            "legacy completed receipt without analyzer_version must not pass is_completed_receipt: {value}"
        ));
    }
    Ok(())
}

#[test]
fn run_receipt_serializes_analyzer_version_from_producer() -> Result<(), String> {
    let build = crate::build_identity::cache_identity();
    let receipt = ReviewCommentsRunReceipt {
        schema_version: "0.1",
        status: "in_progress",
        root_identity: "root".to_string(),
        base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
        head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
        analyzer_version: Some(build.to_string()),
        configured_timeout_ms: 60_000,
        last_completed_phase: None,
        active_phase: Some("input_validation".to_string()),
        active_step: None,
        canonical_analysis_evaluated_seams: None,
        phase_timings: Vec::new(),
        phase_timings_measured_through_unix_ms: None,
        completed_artifacts: Vec::new(),
        missing_artifacts: vec!["comments.json".to_string()],
        reusable_cache_identity: None,
        limitations: Vec::new(),
        non_claims: vec!["static review guidance is advisory evidence only".to_string()],
        atomic_write_status: "not_written",
    };
    let value =
        serde_json::to_value(&receipt).map_err(|err| format!("serialize receipt: {err}"))?;
    if value
        .get("analyzer_version")
        .and_then(|field| field.as_str())
        != Some(build)
    {
        return Err(format!("expected analyzer_version `{build}` in {value}"));
    }
    Ok(())
}
