use super::*;

#[test]
fn two_attempts_same_completed_semantics_have_distinct_attempt_ids() -> Result<(), String> {
    let first = AnalysisAttemptId::from_refresh_generation(3);
    let second = AnalysisAttemptId::from_refresh_generation(4);
    assert_ne!(first, second);
    let completed = "snapshot:sha256:deadbeef";
    let a = CompletedAnalysisSnapshotId::parse(completed).map_err(|e| e.to_string())?;
    let b = CompletedAnalysisSnapshotId::parse(completed).map_err(|e| e.to_string())?;
    assert_eq!(a, b);
    Ok(())
}

#[test]
fn failed_attempt_echo_does_not_parse_as_completed_snapshot() {
    assert_eq!(CompletedAnalysisSnapshotId::parse("snapshot:9").ok(), None);
    assert!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:9")
            .ok()
            .is_some()
    );
}

#[test]
fn completed_snapshot_rejects_attempt_echo() {
    assert_eq!(CompletedAnalysisSnapshotId::parse("snapshot:42").ok(), None);
}

#[test]
fn diagnostic_result_rejects_snapshot_and_attempt_handles() {
    assert_eq!(
        DiagnosticResultId::from_producer_id("snapshot:1").ok(),
        None
    );
    assert_eq!(
        DiagnosticResultId::from_producer_id("snapshot:sha256:abc").ok(),
        None
    );
}

#[test]
fn attempt_id_requires_numeric_refresh_generation() {
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:abc").ok(),
        None
    );
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:").ok(),
        None
    );
    assert!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:9")
            .ok()
            .is_some()
    );
}

#[test]
fn continuation_rejects_diagnostic_result_prefix() {
    assert_eq!(
        ContinuationId::parse_request("ripr-document-diagnostics-v2:0123456789abcdef").ok(),
        None
    );
}

#[test]
fn continuation_rejects_snapshot_rebind() {
    assert_eq!(
        ContinuationId::parse_request("snapshot:sha256:abc").ok(),
        None
    );
}

#[test]
fn attempt_and_completed_types_reject_each_other_wire_values() {
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:sha256:abc").ok(),
        None
    );
    assert_eq!(CompletedAnalysisSnapshotId::parse("snapshot:7").ok(), None);
}

#[test]
fn diagnostic_result_accepts_producer_prefix() -> Result<(), String> {
    DiagnosticResultId::from_producer_id("ripr-document-diagnostics-v2:0123456789abcdef")
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn continuation_alias_and_request_share_parse() -> Result<(), String> {
    let token = "page:2:filter:exposed";
    let from_request = ContinuationId::parse_request(token).map_err(|e| e.to_string())?;
    let from_success = ContinuationId::parse_success_alias(token).map_err(|e| e.to_string())?;
    assert_eq!(from_request, from_success);
    Ok(())
}

#[test]
fn completed_snapshot_needs_a_snapshot_prefix_and_a_second_colon() {
    for accepted in [
        "snapshot:sha256:deadbeef",
        "snapshot:input:abc",
        "snapshot:other:x",
    ] {
        assert_eq!(
            CompletedAnalysisSnapshotId::parse(accepted).map(|id| id.as_str().to_string()),
            Ok(accepted.to_string()),
            "{accepted:?}"
        );
    }
    for refused in ["snapshot:abc", "page:2:filter", "sha256:dead:beef"] {
        assert_eq!(
            CompletedAnalysisSnapshotId::parse(refused),
            Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: refused.to_string(),
                expected: "CompletedAnalysisSnapshotId (completed snapshot handle)",
            }),
            "{refused:?}"
        );
    }
}

#[test]
fn diagnostic_result_needs_a_known_prefix_and_sixteen_hex_digits() {
    let workspace = "ripr-workspace-diagnostics-v2:0123456789abcdef";
    assert_eq!(
        DiagnosticResultId::from_producer_id(workspace).map(|id| id.as_str().to_string()),
        Ok(workspace.to_string())
    );
    for refused in [
        "ripr-document-diagnostics-v2:0123456789abcde",
        "ripr-document-diagnostics-v2:0123456789abcdeg",
        "ripr-other-diagnostics-v2:0123456789abcdef",
    ] {
        assert_eq!(
            DiagnosticResultId::from_producer_id(refused),
            Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: refused.to_string(),
                expected: "DiagnosticResultId",
            }),
            "{refused:?}"
        );
    }
}

#[test]
fn continuation_refuses_every_foreign_identity_prefix() {
    for prefix in [
        "snapshot:",
        "gap:",
        "action:",
        "instruction-",
        "ripr-document-diagnostics-v2:",
        "ripr-workspace-diagnostics-v2:",
    ] {
        let value = format!("{prefix}x");
        assert_eq!(
            ContinuationId::parse_request(&value),
            Err(AnalysisExecutionIdentityParseError::WrongClass {
                value: value.clone(),
                expected: "continuation_id",
            }),
            "{value:?}"
        );
    }
    assert_eq!(
        ContinuationId::parse_success_alias("   "),
        Err(AnalysisExecutionIdentityParseError::Empty)
    );
}

type ParseError = AnalysisExecutionIdentityParseError;

fn wrong_class(value: &str, expected: &'static str) -> ParseError {
    ParseError::WrongClass {
        value: value.to_string(),
        expected,
    }
}

#[test]
fn each_identity_keeps_its_trimmed_wire_spelling() -> Result<(), ParseError> {
    assert_eq!(
        AnalysisAttemptId::from_refresh_generation(12).as_str(),
        "snapshot:12"
    );
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("  snapshot:7\n")?.as_str(),
        "snapshot:7"
    );
    assert_eq!(
        CompletedAnalysisSnapshotId::parse(" snapshot:input:abc ")?.as_str(),
        "snapshot:input:abc"
    );
    assert_eq!(
        DiagnosticResultId::from_producer_id("\tripr-workspace-diagnostics-v2:ABCDEF0123456789")?
            .as_str(),
        "ripr-workspace-diagnostics-v2:ABCDEF0123456789"
    );
    assert_eq!(
        ContinuationId::parse_success_alias(" page:3 ")?.as_str(),
        "page:3"
    );
    Ok(())
}

#[test]
fn blank_values_are_empty_for_every_identity() {
    for blank in ["", "   ", "\n\t"] {
        assert_eq!(
            AnalysisAttemptId::parse_agent_snapshot_id(blank),
            Err(ParseError::Empty)
        );
        assert_eq!(
            CompletedAnalysisSnapshotId::parse(blank),
            Err(ParseError::Empty)
        );
        assert_eq!(
            DiagnosticResultId::from_producer_id(blank),
            Err(ParseError::Empty)
        );
        assert_eq!(ContinuationId::parse_request(blank), Err(ParseError::Empty));
    }
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:"),
        Err(ParseError::Empty)
    );
}

#[test]
fn an_attempt_id_is_the_snapshot_prefix_and_a_u64_generation() {
    let refresh = "refresh-generation AnalysisAttemptId (`snapshot:{generation}`)";
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("gap:9"),
        Err(wrong_class(
            "gap:9",
            "refresh-generation AnalysisAttemptId (`snapshot_id` echo)"
        ))
    );
    for value in [
        "snapshot:-1",
        "snapshot:1.5",
        "snapshot:18446744073709551616",
    ] {
        assert_eq!(
            AnalysisAttemptId::parse_agent_snapshot_id(value),
            Err(wrong_class(value, refresh)),
            "{value}"
        );
    }
    assert_eq!(
        AnalysisAttemptId::parse_agent_snapshot_id("snapshot:18446744073709551615")
            .map(|id| id.as_str().to_string()),
        Ok("snapshot:18446744073709551615".to_string())
    );
}

#[test]
fn parse_errors_name_the_value_and_the_expected_class() {
    assert_eq!(
        ParseError::Empty.to_string(),
        "identity value must not be empty"
    );
    assert_eq!(
        wrong_class("gap:1", "continuation_id").to_string(),
        "value `gap:1` is not a continuation_id"
    );
}

#[test]
fn a_completed_handle_has_at_least_two_colons_after_the_snapshot_prefix() {
    let expected = "CompletedAnalysisSnapshotId (completed snapshot handle)";
    for value in [
        "snapshot:sha256:abc",
        "snapshot:input:abc",
        "snapshot:a:b",
        "snapshot:a:b:c",
    ] {
        assert!(
            CompletedAnalysisSnapshotId::parse(value).ok().is_some(),
            "{value}"
        );
    }
    for value in [
        "snapshot:42",
        "snapshot:abc",
        "snapshot:sha256",
        "gap:a:b",
        "sha256:a:b",
    ] {
        assert_eq!(
            CompletedAnalysisSnapshotId::parse(value),
            Err(wrong_class(value, expected)),
            "{value}"
        );
    }
}

#[test]
fn a_diagnostic_result_needs_a_producer_prefix_and_a_16_hex_digest() {
    assert!(
        DiagnosticResultId::from_producer_id("ripr-workspace-diagnostics-v2:0123456789abcdef")
            .ok()
            .is_some()
    );
    assert_eq!(
        DiagnosticResultId::from_producer_id("0123456789abcdef"),
        Err(wrong_class(
            "0123456789abcdef",
            "DiagnosticResultId (`<prefix>:<digest>`)"
        ))
    );
    for value in [
        "ripr-document-diagnostics-v1:0123456789abcdef",
        "ripr-document-diagnostics-v2:0123456789abcde",
        "ripr-document-diagnostics-v2:0123456789abcdef0",
        "ripr-document-diagnostics-v2:0123456789abcdeg",
        "ripr-document-diagnostics-v2:ghijklmnopqrstuv",
    ] {
        assert_eq!(
            DiagnosticResultId::from_producer_id(value),
            Err(wrong_class(value, "DiagnosticResultId")),
            "{value}"
        );
    }
}

#[test]
fn a_continuation_refuses_every_other_identity_class_by_label() {
    for value in [
        "snapshot:3",
        "gap:abc",
        "action:repair",
        "instruction-7",
        "ripr-document-diagnostics-v2:0123456789abcdef",
        "ripr-workspace-diagnostics-v2:0123456789abcdef",
    ] {
        assert_eq!(
            ContinuationId::parse_request(value),
            Err(wrong_class(value, "continuation_id")),
            "{value}"
        );
        assert_eq!(
            ContinuationId::parse_success_alias(value),
            Err(wrong_class(value, "continuation_identity")),
            "{value}"
        );
    }
    // A prefix only counts at the start of the value.
    assert!(ContinuationId::parse_request("page:gap:2").ok().is_some());
}
