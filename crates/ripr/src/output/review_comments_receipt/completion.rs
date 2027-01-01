//! Shared by the CLI receipt reader and the xtask review-comments validator.
use serde_json::{Map, Value};

pub(crate) fn validate_completion(receipt: &Map<String, Value>, violations: &mut Vec<String>) {
    if receipt
        .get("last_completed_phase")
        .is_none_or(|value| value.as_str() != Some("artifact_io"))
    {
        violations
            .push("complete run_receipt.last_completed_phase must be artifact_io".to_string());
    }
    if !receipt.get("active_phase").is_some_and(Value::is_null) {
        violations.push("complete run_receipt.active_phase must be null".to_string());
    }
    if receipt
        .get("completed_artifacts")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        violations.push("complete run_receipt.completed_artifacts must not be empty".to_string());
    }
    if receipt
        .get("missing_artifacts")
        .and_then(Value::as_array)
        .is_some_and(|artifacts| !artifacts.is_empty())
    {
        violations.push("complete run_receipt.missing_artifacts must be empty".to_string());
    }
}
