#![cfg(not(ripr_lib_test_skip = "output"))]
//! Which JSON documents are read as this writer's receipt. Each case edits one
//! part of an accepted receipt.

use super::{AGENT_RECEIPT_SCHEMA_VERSION, VERIFICATION_NOT_RUN, is_agent_workflow_receipt};
use serde_json::{Value, json};

/// A receipt whose analysis outcome could not be read, which carries no
/// outcome object.
fn receipt() -> Value {
    let artifact = |path: &str| json!({ "path": path, "sha256": format!("sha256:{}", "0123456789abcdef".repeat(4)) });
    json!({
        "tool": "ripr",
        "schema_version": AGENT_RECEIPT_SCHEMA_VERSION,
        "status": super::expected_agent_receipt_status_for_projection(Some("missing")),
        "analysis_outcome_status": "missing",
        "analysis_outcome": null,
        "analysis_outcome_error": "no outcome was recorded",
        "seam": { "seam_id": "67fc764ba37d77bd", "change": "improved" },
        "provenance": {
            "seam_id": "67fc764ba37d77bd",
            "movement": "improved",
            "before_artifact": artifact("before.json"),
            "after_artifact": artifact("after.json"),
            "verify_artifact": artifact("verify.json"),
        },
        "verification": { "status": VERIFICATION_NOT_RUN, "commands_run": [] },
        "summary": { "next_action": { "kind": "none" } },
        "test_changed": null,
        "inputs": { "before": "before.json", "after": "after.json", "agent_verify_json": "verify.json" },
    })
}

/// Whether the receipt is still read as one with the value at `pointer`
/// replaced.
fn reads_with(pointer: &str, value: Value) -> Result<bool, String> {
    let mut receipt = receipt();
    *receipt
        .pointer_mut(pointer)
        .ok_or_else(|| format!("premise: the receipt holds {pointer}"))? = value;
    Ok(is_agent_workflow_receipt(&receipt))
}

#[test]
fn a_receipt_needs_each_of_its_parts() -> Result<(), String> {
    assert!(is_agent_workflow_receipt(&receipt()));
    let mut kept = Vec::new();
    for (pointer, value) in [
        ("/tool", json!("other")),
        ("/schema_version", json!("0.1")),
        ("/status", json!("another status")),
        ("/analysis_outcome_status", json!("unheard of")),
        ("/analysis_outcome", json!({})),
        ("/analysis_outcome_error", json!(null)),
        ("/seam/seam_id", json!(" ")),
        ("/seam/seam_id", json!("another seam")),
        ("/provenance/seam_id", json!("another seam")),
        ("/seam/change", json!("regressed")),
        ("/seam/change", json!(null)),
        ("/provenance/movement", json!("regressed")),
        ("/verification/status", json!("passed")),
        ("/verification/commands_run", json!(null)),
        ("/verification/commands_run", json!(["cargo test", 1])),
        ("/summary/next_action/kind", json!(null)),
        ("/summary/next_action/kind", json!("")),
        ("/test_changed", json!(false)),
    ] {
        if reads_with(pointer, value.clone())? {
            kept.push(format!("{pointer} = {value}"));
        }
    }
    assert!(kept.is_empty(), "still read as a receipt: {kept:#?}");
    // `test_changed` names a test, or is null, but is always written.
    assert!(reads_with("/test_changed", json!("tests/a.rs::holds"))?);
    assert!(reads_with(
        "/verification/commands_run",
        json!(["cargo test"])
    )?);
    let mut unwritten = receipt();
    if let Some(fields) = unwritten.as_object_mut() {
        fields.remove("test_changed");
    }
    assert!(!is_agent_workflow_receipt(&unwritten));
    Ok(())
}

#[test]
fn a_receipt_needs_each_input_with_its_digest() -> Result<(), String> {
    let digest = "0123456789abcdef".repeat(4);
    for (input, artifact) in [
        ("before", "before_artifact"),
        ("after", "after_artifact"),
        ("agent_verify_json", "verify_artifact"),
    ] {
        for (pointer, value) in [
            (format!("/inputs/{input}"), json!(" ")),
            (format!("/inputs/{input}"), json!(null)),
            (format!("/provenance/{artifact}/path"), json!("")),
            (format!("/provenance/{artifact}/path"), json!(7)),
            (format!("/provenance/{artifact}/sha256"), json!(null)),
            (format!("/provenance/{artifact}/sha256"), json!(digest)),
            (
                format!("/provenance/{artifact}/sha256"),
                json!(format!("sha256:{}", &digest[1..])),
            ),
            (
                format!("/provenance/{artifact}/sha256"),
                json!(format!("sha256:{}g", &digest[1..])),
            ),
        ] {
            assert!(!reads_with(&pointer, value.clone())?, "{pointer} = {value}");
        }
    }
    Ok(())
}

#[test]
fn a_receipt_of_another_writer_is_not_read_as_this_one() {
    for field in [
        "kind",
        "canonical_gap_id",
        "verify_command",
        "verify_status",
        "current_head",
        "written_at",
    ] {
        let mut other = receipt();
        other[field] = json!("written by another command");
        assert!(!is_agent_workflow_receipt(&other), "{field}");
    }
}
