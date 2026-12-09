#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

fn sample_receipt() -> FeedbackReceipt {
    FeedbackReceipt {
        feedback_id: "fb-1".to_string(),
        idempotency_key: "key-1".to_string(),
        identity: ResultIdentity {
            snapshot_id: "snap-1".to_string(),
            canonical_item: None,
            route_digest: Some("add_missing_test".to_string()),
            attempt_id: None,
            receipt_id: None,
        },
        actor_kind: ActorKind::Agent,
        review_status: ReviewStatus::Unreviewed,
        review_actor_kind: None,
        reason: FeedbackReason::UsefulLimitation,
        judgment_override: None,
        note: None,
        reference_state: ReferenceState::Current,
        recorded_at: "unix_ms:1".to_string(),
    }
}

#[test]
fn receipt_json_round_trips_and_states_non_effects() -> Result<(), String> {
    let rendered = render_receipt_document(&sample_receipt(), "created")?;
    let value: Value = serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["kind"], "usefulness_feedback_receipt");
    assert_eq!(value["actor_kind"], "agent");
    assert_eq!(value["review_status"], "unreviewed");
    assert_eq!(value["policy_effects"]["suppressions"], "unchanged");
    assert_eq!(value["policy_effects"]["gates"], "unchanged");
    let restored = rendered_receipt_from_value(&value)?;
    assert_eq!(restored.feedback_id, "fb-1");
    assert!(restored.identity.canonical_item.is_none());
    assert_eq!(restored.actor_kind, ActorKind::Agent);
    Ok(())
}

#[test]
fn malformed_kind_fails_closed() -> Result<(), String> {
    let value = serde_json::json!({"kind": "gate-decision", "schema_version": "0.1"});
    let error = rendered_receipt_from_value(&value)
        .err()
        .ok_or_else(|| "wrong kind".to_string())?;
    assert!(error.contains("usefulness_feedback_receipt"));
    Ok(())
}
