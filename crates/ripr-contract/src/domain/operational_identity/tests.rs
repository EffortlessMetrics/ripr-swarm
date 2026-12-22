use super::*;
use crate::domain::{
    AnalysisAttemptId, CanonicalItemId, CompletedAnalysisSnapshotId, DiagnosticResultId,
};

type ParseError = OperationalIdentityParseError;

fn wrong_class(value: &str, expected: &'static str) -> ParseError {
    ParseError::WrongClass {
        value: value.to_string(),
        expected,
    }
}

#[test]
fn command_id_rejects_every_other_identity_prefix() {
    for value in [
        "snapshot:3",
        "snapshot:sha256:abc",
        "gap:0102030405060708",
        "repair-attempt-0123456789abcdef01234567",
        "instruction-semantic:abc",
        "action:repair",
        "probe:demo",
        "ripr-document-diagnostics-v2:0123456789abcdef",
    ] {
        assert_eq!(
            CommandId::parse(value),
            Err(wrong_class(value, "CommandId")),
            "{value:?}"
        );
    }
}

#[test]
fn receipt_id_accepts_only_repair_attempt_bound_wire() -> Result<(), String> {
    let accepted = "repair-attempt-0123456789abcdef01234567";
    assert_eq!(
        ReceiptId::parse(accepted).map(|id| id.as_str().to_string()),
        Ok(accepted.to_string())
    );
    for refused in [
        "receipt:absent",
        "snapshot:1",
        "gap:0102030405060708",
        "ripr:agent:verify",
        "repair-attempt-short",
        "repair-attempt-0123456789abcdef0123456g",
    ] {
        assert_eq!(ReceiptId::parse(refused).ok(), None, "{refused:?}");
    }
    Ok(())
}

#[test]
fn command_id_and_receipt_id_do_not_parse_each_other_wires() {
    let command = "ripr:agent:verify";
    assert!(CommandId::parse(command).ok().is_some());
    assert_eq!(
        ReceiptId::parse(command).ok(),
        None,
        "command routes are not receipt handles"
    );
    let receipt = "repair-attempt-0123456789abcdef01234567";
    assert!(ReceiptId::parse(receipt).ok().is_some());
    assert_eq!(
        CommandId::parse(receipt).ok(),
        None,
        "attempt receipt handles are not command routes"
    );
}

#[test]
fn analysis_execution_identities_stay_out_of_operational_slots() {
    assert_eq!(
        CommandId::parse("snapshot:9").ok(),
        None,
        "refresh generation is AnalysisAttemptId"
    );
    assert_eq!(
        ReceiptId::parse("snapshot:sha256:deadbeef").ok(),
        None,
        "completed snapshot handles are not receipt ids"
    );
    assert!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:9")
            .ok()
            .is_some()
    );
    assert!(
        CompletedAnalysisSnapshotId::parse("snapshot:sha256:deadbeef")
            .ok()
            .is_some()
    );
}

#[test]
fn canonical_gap_ids_stay_out_of_command_and_receipt_slots() -> Result<(), String> {
    let gap = "gap:0102030405060708";
    CanonicalItemId::from_canonical_gap_id(gap).map_err(|error| error.to_string())?;
    assert_eq!(CommandId::parse(gap).ok(), None);
    assert_eq!(ReceiptId::parse(gap).ok(), None);
    Ok(())
}

#[test]
fn diagnostic_result_prefixes_stay_out_of_command_id_slot() {
    let value = "ripr-workspace-diagnostics-v2:0123456789abcdef";
    assert!(DiagnosticResultId::from_producer_id(value).ok().is_some());
    assert_eq!(CommandId::parse(value).ok(), None);
    assert_eq!(ReceiptId::parse(value).ok(), None);
}

#[test]
fn repair_attempt_wire_helper_agrees_with_receipt_parser() -> Result<(), String> {
    let wire = "repair-attempt-abcdef0123456789abcdef01";
    assert!(repair_attempt_wire_is_valid(wire));
    ReceiptId::parse(wire).map_err(|error| error.to_string())?;
    assert!(!repair_attempt_wire_is_valid("repair-attempt-tooshort"));
    assert!(!repair_attempt_wire_is_valid(&format!("{wire} ")));
    assert!(!repair_attempt_wire_is_valid(&format!("{wire}\n")));
    Ok(())
}

#[test]
fn blank_and_nul_values_fail_closed_for_operational_identities() {
    for blank in ["", "   ", "\n\t"] {
        assert_eq!(CommandId::parse(blank), Err(ParseError::Empty));
        assert_eq!(ReceiptId::parse(blank), Err(ParseError::Empty));
    }
    assert_eq!(CommandId::parse("cmd\0tail"), Err(ParseError::EmbeddedNul));
    assert_eq!(
        ReceiptId::parse("repair-attempt-\0"),
        Err(ParseError::EmbeddedNul)
    );
}

#[test]
fn command_id_preserves_trimmed_spelling() -> Result<(), ParseError> {
    let id = CommandId::parse("  ripr:agent:packet  ")?;
    assert_eq!(id.as_str(), "ripr:agent:packet");
    Ok(())
}
