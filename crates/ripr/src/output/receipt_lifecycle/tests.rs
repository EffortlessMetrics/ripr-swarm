#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use serde_json::json;

#[test]
fn normalizes_legacy_presence_labels() {
    assert_eq!(normalize_receipt_lifecycle_state("present"), RECEIPT_FOUND);
    assert_eq!(
        normalize_receipt_lifecycle_state("missing"),
        RECEIPT_MISSING
    );
    assert_eq!(
        normalize_receipt_lifecycle_state("not_attempted"),
        RECEIPT_NOT_APPLICABLE
    );
}

#[test]
fn unknown_or_blank_receipt_state_fails_closed_to_missing() {
    // #18303: no pass-through of non-canonical tokens.
    for raw in [
        "Verified",
        "verified",
        "zz_unmapped_token",
        "",
        "   ",
        "\t\n",
    ] {
        assert_eq!(
            normalize_receipt_lifecycle_state(raw),
            RECEIPT_MISSING,
            "`{raw:?}` must fail closed to receipt_missing"
        );
    }
    // Control: known spellings remain case-insensitive and trimmed.
    assert_eq!(normalize_receipt_lifecycle_state(" Found "), RECEIPT_FOUND);
    assert_eq!(normalize_receipt_lifecycle_state("STALE"), RECEIPT_STALE);
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({"receipt_state": "Verified"})),
        RECEIPT_MISSING
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({"summary": {"receipt_state": "  "}})),
        RECEIPT_MISSING
    );
    assert!(!receipt_lifecycle_state_is_present("zz_unmapped_token"));
}

#[test]
fn maps_static_movement_to_lifecycle_state() {
    assert_eq!(
        receipt_lifecycle_state_from_movement(Some("improved")),
        RECEIPT_MOVEMENT_IMPROVED
    );
    assert_eq!(
        receipt_lifecycle_state_from_movement(Some("unchanged")),
        RECEIPT_MOVEMENT_UNCHANGED
    );
    assert_eq!(
        receipt_lifecycle_state_from_movement(Some("regressed")),
        RECEIPT_MISSING,
        "unrecognized movement must default to missing, not found (#2404 fail-closed)"
    );
}

#[test]
fn absent_movement_defaults_to_missing_not_found() {
    // #2404: None and empty movement must not confirm a receipt exists.
    assert_eq!(receipt_lifecycle_state_from_movement(None), RECEIPT_MISSING);
    assert_eq!(
        receipt_lifecycle_state_from_movement(Some("")),
        RECEIPT_MISSING
    );
}

#[test]
fn extracts_lifecycle_state_from_receipt_json() {
    let receipt = json!({
        "provenance": {"movement": "improved"},
        "summary": {"next_action": {"kind": "improved"}}
    });
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&receipt),
        RECEIPT_MOVEMENT_IMPROVED
    );
}

fn canonical_receipt_write_value(verify_status: &str) -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "receipt",
        "canonical_gap_id": "gap:5a536229e5ed368b",
        "packet_id": null,
        "packet_id_available": false,
        "verify_command": "cargo test large_order_gets_discount",
        "verify_status": verify_status,
        "current_head": "f0500079aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "written_at": "2026-10-04T23:00:00Z",
        "limits_note": "Static evidence only. Receipt records what was run; does not certify semantic correctness."
    })
}

#[test]
fn canonical_receipt_write_artifact_is_found_not_missing() -> Result<(), String> {
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let rendered = crate::app::receipt::write_receipt(&crate::app::receipt::ReceiptWriteOptions {
        canonical_gap_id: "gap:5a536229e5ed368b".to_string(),
        packet_id: None,
        verify_command: "cargo test large_order_gets_discount".to_string(),
        verify_status: "not_run".to_string(),
        current_head: None,
        out: None,
        json: true,
        root: None,
    })
    .map_err(|err| format!("fixture setup: canonical writer must emit JSON: {err}"))?;
    let receipt: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("fixture setup: writer JSON must parse: {err}"))?;

    assert_eq!(receipt["schema_version"], "0.1");
    assert_eq!(receipt["kind"], "receipt");
    assert!(
        receipt["verify_status"]
            .as_str()
            .is_some_and(|status| !status.is_empty()),
        "fixture setup: writer must emit verify_status"
    );
    assert!(
        receipt.pointer("/provenance/movement").is_none(),
        "canonical writer shape must not carry provenance.movement"
    );

    let state = receipt_lifecycle_state_from_receipt_value(&receipt);
    assert_eq!(
        state, RECEIPT_FOUND,
        "a parsed canonical receipt write artifact is present; receipt_missing is a false negative"
    );
    assert!(
        receipt_lifecycle_state_is_present(&state),
        "pr-ledger consumers treat receipt_found as present"
    );

    for status in ["passed", "failed", "not_run", "unknown"] {
        let from_shape =
            receipt_lifecycle_state_from_receipt_value(&canonical_receipt_write_value(status));
        assert_eq!(
            from_shape, RECEIPT_FOUND,
            "canonical writer shape with verify_status {status} must be found, not {from_shape}"
        );
    }
    Ok(())
}

#[test]
fn incomplete_or_unrecognized_receipt_json_stays_missing() {
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({})),
        RECEIPT_MISSING,
        "empty JSON is absent movement, not a found receipt (#2404)"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "kind": "receipt"
        })),
        RECEIPT_MISSING,
        "kind/schema without verify_status is not a valid receipt write artifact"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "kind": "usefulness_feedback_receipt",
            "verify_status": "passed"
        })),
        RECEIPT_MISSING,
        "a different kind with verify_status is unrecognized, not found"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "kind": "receipt",
            "verify_status": "bogus"
        })),
        RECEIPT_MISSING,
        "unrecognized verify_status must stay fail-closed"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "kind": "receipt",
            "verify_status": "passed"
        })),
        RECEIPT_MISSING,
        "kind/schema/status without writer required fields is not found"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": "gap:5a536229e5ed368b",
            "verify_command": "cargo test large_order_gets_discount",
            "verify_status": "passed",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "missing current_head is incomplete, not found"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "verify_command": "cargo test large_order_gets_discount",
            "verify_status": "passed",
            "current_head": "f0500079aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "missing canonical_gap_id is incomplete, not found"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": "gap:5a536229e5ed368b",
            "verify_status": "passed",
            "current_head": "f0500079aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "missing verify_command is incomplete, not found"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": "gap:5a536229e5ed368b",
            "verify_command": "cargo test large_order_gets_discount",
            "verify_status": " passed ",
            "current_head": "f0500079aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "whitespace-padded verify_status is not a canonical token"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": "gap:5a536229e5ed368b",
            "verify_command": "cargo test large_order_gets_discount",
            "verify_status": "passed",
            "current_head": "x",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "malformed current_head is not a valid receipt write artifact"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": " ",
            "verify_command": "cargo test large_order_gets_discount",
            "verify_status": "passed",
            "current_head": "f0500079aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "whitespace-only canonical_gap_id is incomplete, not found"
    );
    assert_eq!(
        receipt_lifecycle_state_from_receipt_value(&json!({
            "schema_version": "0.1",
            "tool": "ripr",
            "kind": "receipt",
            "canonical_gap_id": "gap:5a536229e5ed368b",
            "verify_command": " ",
            "verify_status": "passed",
            "current_head": "f0500079aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "written_at": "2026-10-04T23:00:00Z"
        })),
        RECEIPT_MISSING,
        "whitespace-only verify_command is incomplete, not found"
    );
}
