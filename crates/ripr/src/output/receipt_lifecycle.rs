//! Shared receipt lifecycle labels for start-here surfaces.
//!
//! These labels describe whether static receipt evidence exists and how it
//! relates to the selected gap. They do not claim runtime adequacy, mutation
//! proof, gate eligibility, or merge readiness.

use serde_json::Value;

pub const RECEIPT_MISSING: &str = "receipt_missing";
pub const RECEIPT_FOUND: &str = "receipt_found";
pub const RECEIPT_STALE: &str = "receipt_stale";
pub const RECEIPT_GAP_MISMATCH: &str = "receipt_gap_mismatch";
pub const RECEIPT_MOVEMENT_IMPROVED: &str = "receipt_movement_improved";
pub const RECEIPT_MOVEMENT_UNCHANGED: &str = "receipt_movement_unchanged";
pub const RECEIPT_NOT_APPLICABLE: &str = "receipt_not_applicable";

pub fn normalize_receipt_lifecycle_state(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "missing" | "missing_receipt" | RECEIPT_MISSING => RECEIPT_MISSING.to_string(),
        "present" | "found" | RECEIPT_FOUND => RECEIPT_FOUND.to_string(),
        "stale" | "stale_receipt" | RECEIPT_STALE => RECEIPT_STALE.to_string(),
        "gap_mismatch" | "mismatch" | RECEIPT_GAP_MISMATCH => RECEIPT_GAP_MISMATCH.to_string(),
        "improved" | "receipt_improved" | "movement_improved" | RECEIPT_MOVEMENT_IMPROVED => {
            RECEIPT_MOVEMENT_IMPROVED.to_string()
        }
        "unchanged" | "receipt_unchanged" | "movement_unchanged" | RECEIPT_MOVEMENT_UNCHANGED => {
            RECEIPT_MOVEMENT_UNCHANGED.to_string()
        }
        "not_attempted"
        | "not_applicable"
        | "not_available"
        | "n/a"
        | "none"
        | RECEIPT_NOT_APPLICABLE => RECEIPT_NOT_APPLICABLE.to_string(),
        // Fail-closed (#18303, same doctrine as #2404): a blank, unrecognized
        // or differently-spelled token (`verified`, typo, schema drift) does
        // not confirm a receipt exists, and must never be echoed as if it were
        // one of the seven canonical states. Known spellings stay
        // case-insensitive via the lowercase above.
        _ => RECEIPT_MISSING.to_string(),
    }
}

pub fn receipt_lifecycle_state(raw: Option<&str>) -> String {
    raw.map(normalize_receipt_lifecycle_state)
        .unwrap_or_else(|| RECEIPT_MISSING.to_string())
}

pub(super) fn recognized_receipt_movement_lifecycle(movement: &str) -> Option<&'static str> {
    match movement.trim().to_ascii_lowercase().as_str() {
        "improved" | "receipt_improved" | "movement_improved" | RECEIPT_MOVEMENT_IMPROVED => {
            Some(RECEIPT_MOVEMENT_IMPROVED)
        }
        "unchanged" | "receipt_unchanged" | "movement_unchanged" | RECEIPT_MOVEMENT_UNCHANGED => {
            Some(RECEIPT_MOVEMENT_UNCHANGED)
        }
        "missing" | "missing_receipt" | RECEIPT_MISSING => Some(RECEIPT_MISSING),
        "stale" | "stale_receipt" | RECEIPT_STALE => Some(RECEIPT_STALE),
        "gap_mismatch" | "mismatch" | RECEIPT_GAP_MISMATCH => Some(RECEIPT_GAP_MISMATCH),
        // "changed" is a generic movement direction from actionable-gap receipts
        // (summary.next_action.kind). It confirms the receipt exists and the
        // evidence was reviewed — map to RECEIPT_FOUND, not the unrecognized
        // default. Without this, the fail-closed default (#2404) would
        // downgrade a receipt that explicitly reports a movement to MISSING.
        "changed" | "present" | "found" => Some(RECEIPT_FOUND),
        "not_attempted"
        | "not_applicable"
        | "not_available"
        | "n/a"
        | "none"
        | RECEIPT_NOT_APPLICABLE => Some(RECEIPT_NOT_APPLICABLE),
        _ => None,
    }
}

pub(super) fn receipt_movement_is_recognized(movement: &str) -> bool {
    recognized_receipt_movement_lifecycle(movement).is_some()
        || matches!(
            movement.trim().to_ascii_lowercase().as_str(),
            "closed" | "resolved" | "receipt_movement_resolved" | "worsened" | "unknown"
        )
}

pub fn receipt_lifecycle_state_from_movement(movement: Option<&str>) -> String {
    let Some(movement) = movement
        .map(str::trim)
        .filter(|movement| !movement.is_empty())
    else {
        // Fail-closed (#2404): an absent movement does not confirm a receipt
        // exists. Default to missing rather than found — the cardinal-sin
        // doctrine applies: under-emit before over-emit on the affirmative
        // receipt-lifecycle state.
        return RECEIPT_MISSING.to_string();
    };
    recognized_receipt_movement_lifecycle(movement)
        .unwrap_or(RECEIPT_MISSING)
        .to_string()
}

pub fn receipt_lifecycle_state_from_presence(
    receipt_present: bool,
    receipt_input_present: bool,
) -> String {
    if receipt_present {
        RECEIPT_FOUND.to_string()
    } else if receipt_input_present {
        RECEIPT_MISSING.to_string()
    } else {
        RECEIPT_NOT_APPLICABLE.to_string()
    }
}

pub fn receipt_lifecycle_state_from_receipt_value(receipt: &Value) -> String {
    if let Some(state) = string_path(receipt, &["summary", "receipt_state"])
        .or_else(|| string_path(receipt, &["receipt_state"]))
        .or_else(|| string_path(receipt, &["receipt", "state"]))
    {
        return normalize_receipt_lifecycle_state(&state);
    }

    let movement = string_path(receipt, &["provenance", "movement"])
        .or_else(|| string_path(receipt, &["static_movement", "state"]))
        .or_else(|| string_path(receipt, &["seam", "change"]))
        .or_else(|| string_path(receipt, &["summary", "next_action", "kind"]));
    if movement.is_some() {
        return receipt_lifecycle_state_from_movement(movement.as_deref());
    }

    // Canonical `ripr receipt write` artifacts (RIPR-SPEC-0079 schema 0.1)
    // carry `kind`, `schema_version`, `verify_status`, and the other
    // required writer fields instead of legacy `provenance.movement`.
    // Parsing that complete shape proves presence; mapping it to
    // RECEIPT_MISSING is a false negative, not #2404 fail-closed
    // conservatism. Incomplete or unrecognized JSON still defaults to
    // missing below.
    if canonical_receipt_write_presence(receipt) {
        return RECEIPT_FOUND.to_string();
    }

    receipt_lifecycle_state_from_movement(None)
}

fn nonempty_field<'a>(receipt: &'a Value, key: &str) -> Option<&'a str> {
    receipt
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn canonical_current_head(receipt: &Value) -> bool {
    nonempty_field(receipt, "current_head")
        .is_some_and(|head| head.len() == 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn canonical_receipt_write_presence(receipt: &Value) -> bool {
    // Mirror `app::receipt::validate_receipt_structure` required keys, the
    // writer's `trim().is_empty()` rejection, and the 40-hex `current_head`
    // shape without depending on the app layer.
    // This is not git HEAD binding; a malformed SHA stays missing.
    receipt.get("kind").and_then(Value::as_str) == Some("receipt")
        && receipt.get("schema_version").and_then(Value::as_str) == Some("0.1")
        && receipt.get("tool").and_then(Value::as_str) == Some("ripr")
        && nonempty_field(receipt, "canonical_gap_id").is_some()
        && nonempty_field(receipt, "verify_command").is_some()
        && matches!(
            receipt.get("verify_status").and_then(Value::as_str),
            Some("passed" | "failed" | "not_run" | "unknown")
        )
        && canonical_current_head(receipt)
        && nonempty_field(receipt, "written_at").is_some()
}

pub fn receipt_lifecycle_state_is_present(state: &str) -> bool {
    matches!(
        normalize_receipt_lifecycle_state(state).as_str(),
        RECEIPT_FOUND | RECEIPT_MOVEMENT_IMPROVED | RECEIPT_MOVEMENT_UNCHANGED
    )
}

fn string_path(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    current.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests;
