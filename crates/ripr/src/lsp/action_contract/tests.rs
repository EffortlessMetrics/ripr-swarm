#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use tower_lsp_server::ls_types::{DiagnosticSeverity, Position, Range};

fn gap_diagnostic() -> Diagnostic {
    Diagnostic {
        range: Range {
            start: Position {
                line: 11,
                character: 0,
            },
            end: Position {
                line: 11,
                character: 120,
            },
        },
        severity: Some(DiagnosticSeverity::WARNING),
        code: Some(NumberOrString::String(
            "ripr-gap-MissingBoundaryAssertion".to_string(),
        )),
        code_description: None,
        source: Some("ripr".to_string()),
        message: "ripr gap: MissingBoundaryAssertion".to_string(),
        related_information: None,
        tags: None,
        data: Some(serde_json::json!({
            "gap_id": "gap:pr:pricing:threshold-boundary",
            "canonical_gap_id": "gap:rust:pricing:threshold-boundary",
            "seam_id": "seam-a",
            "finding_id": "finding-a"
        })),
    }
}

fn inputs_for<'a>(diagnostic: Option<&'a Diagnostic>) -> ActionDataInputs<'a> {
    ActionDataInputs {
        action_kind: "quickfix.ripr.inspect",
        action_name: "copy_gap_repair_packet",
        command_id: "ripr.copyContext",
        required_client_capability: "ripr.copyContext",
        diagnostic,
        input_identity: Some("input:fnv1a64:0123456789abcdef".to_string()),
        evidence_identity: Some(serde_json::json!({"snapshot_id": null})),
        disabled_reason: None,
    }
}

#[test]
fn closed_disabled_reason_vocabulary_is_disjoint_unique_and_complete() -> Result<(), String> {
    let all = [
        ActionDisabledReason::AnalysisNotCurrent,
        ActionDisabledReason::StaleSnapshot,
        ActionDisabledReason::StaleDocument,
        ActionDisabledReason::ClientCapabilityMissing,
        ActionDisabledReason::VerificationRouteUnavailable,
        ActionDisabledReason::ReceiptRouteUnavailable,
        ActionDisabledReason::PreviewOrStaticLimitation,
        ActionDisabledReason::RepairRouteNotReady,
        ActionDisabledReason::UncommittedProductionChange,
        ActionDisabledReason::SeamEvidenceDeferred,
        ActionDisabledReason::SeamInventoryNotEnabled,
        ActionDisabledReason::WorkspaceRootBlocked,
        ActionDisabledReason::FixSiteUnavailable,
        ActionDisabledReason::ExactReplacementUnavailable,
        ActionDisabledReason::AmbiguousFixSite,
        ActionDisabledReason::OutsideAllowedEditSurface,
        ActionDisabledReason::ConfigurationInvalid,
    ];
    let mut names = std::collections::BTreeSet::new();
    for reason in all {
        if !names.insert(reason.as_str()) {
            return Err(format!("duplicate reason name: {}", reason.as_str()));
        }
        let emitted = EMITTED_DISABLED_REASONS.contains(&reason);
        let reserved = RESERVED_DISABLED_REASONS.contains(&reason);
        if emitted == reserved {
            return Err(format!(
                "reason {} must sit in exactly one of emitted/reserved",
                reason.as_str()
            ));
        }
        if disabled_reason_emittable(reason) != emitted {
            return Err(format!(
                "emit guard disagrees with the emitted set for {}",
                reason.as_str()
            ));
        }
    }
    if names.len() != EMITTED_DISABLED_REASONS.len() + RESERVED_DISABLED_REASONS.len() {
        return Err("emitted + reserved must cover the whole vocabulary".to_string());
    }
    Ok(())
}

#[test]
fn emitted_disabled_reasons_name_a_next_step() -> Result<(), String> {
    // #9244 item 2: a reason must say what to do, not only restate that
    // the action is disabled.
    for reason in EMITTED_DISABLED_REASONS {
        let text = reason.human_reason();
        let names_next_step = [
            "wait",
            "refresh",
            "run ",
            "inspect",
            "resolve",
            "refresh analysis",
        ]
        .iter()
        .any(|cue| text.contains(cue));
        if !names_next_step {
            return Err(format!(
                "{} reason names no next step: {text}",
                reason.as_str()
            ));
        }
    }
    Ok(())
}

#[test]
fn action_data_payload_shape_is_bounded_and_versioned() -> Result<(), String> {
    let diagnostic = gap_diagnostic();
    let payload = action_data(&inputs_for(Some(&diagnostic)));
    let object = payload
        .as_object()
        .ok_or_else(|| "payload must be an object".to_string())?;
    let expected_keys = [
        "action_class",
        "action_id",
        "action_kind",
        "action_name",
        "canonical_gap_id",
        "diagnostic_id",
        "evidence_identity",
        "finding_id",
        "gap_id",
        "input_identity",
        "required_client_capability",
        "schema_version",
        "seam_id",
    ];
    let actual_keys = object.keys().map(String::as_str).collect::<Vec<_>>();
    if actual_keys != expected_keys {
        return Err(format!(
            "payload keys drifted: expected {expected_keys:?}, got {actual_keys:?}"
        ));
    }
    if payload["schema_version"] != RIPR_CODE_ACTION_DATA_SCHEMA_VERSION {
        return Err(format!("schema version drifted: {payload}"));
    }
    if payload["action_class"] != "inspect" {
        return Err(format!("action class drifted: {payload}"));
    }
    if payload["action_kind"] != "quickfix.ripr.inspect" {
        return Err(format!("action kind drifted: {payload}"));
    }
    if payload["action_name"] != "copy_gap_repair_packet" {
        return Err(format!("action name missing: {payload}"));
    }
    if payload["diagnostic_id"] != "ripr-gap-MissingBoundaryAssertion" {
        return Err(format!("diagnostic id missing: {payload}"));
    }
    if payload["canonical_gap_id"] != "gap:rust:pricing:threshold-boundary" {
        return Err(format!("canonical gap id missing: {payload}"));
    }
    if payload["input_identity"] != "input:fnv1a64:0123456789abcdef" {
        return Err(format!("input identity missing: {payload}"));
    }
    if payload.get("disabled_reason").is_some() {
        return Err("enabled actions must not carry disabled_reason".to_string());
    }
    let serialized = payload.to_string();
    // The needles are built programmatically so check-local-context does
    // not flag a drive-letter prefix literal in this source file (same
    // precedent as app/annotations.rs).
    const BACKSLASH: char = '\\';
    if serialized.contains("/workspace") {
        return Err(format!("payload leaks an absolute path: {serialized}"));
    }
    let unc_prefix = format!("{BACKSLASH}{BACKSLASH}");
    if serialized.contains(&unc_prefix) {
        return Err(format!("payload leaks a UNC path: {serialized}"));
    }
    for letter in b'A'..=b'Z' {
        let letter = char::from(letter);
        for separator in [BACKSLASH, '/'] {
            let drive_prefix = format!("{letter}:{separator}");
            if serialized.contains(&drive_prefix) {
                return Err(format!(
                    "payload leaks a drive-letter path ({drive_prefix}): {serialized}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn action_id_is_deterministic_and_distinct_across_actions() -> Result<(), String> {
    let diagnostic = gap_diagnostic();
    let first = action_data(&inputs_for(Some(&diagnostic)));
    let second = action_data(&inputs_for(Some(&diagnostic)));
    if first["action_id"] != second["action_id"] {
        return Err("action_id must be stable across calls".to_string());
    }
    let mut other_command = inputs_for(Some(&diagnostic));
    other_command.command_id = "ripr.copyAgentVerifyCommand";
    let other_command = action_data(&other_command);
    if first["action_id"] == other_command["action_id"] {
        return Err("action_id must differ across commands".to_string());
    }
    let mut other_kind = inputs_for(Some(&diagnostic));
    other_kind.action_kind = "quickfix.ripr.navigate";
    let other_kind = action_data(&other_kind);
    if first["action_id"] == other_kind["action_id"] {
        return Err("action_id must differ across action classes".to_string());
    }
    let mut other_name = inputs_for(Some(&diagnostic));
    other_name.action_name = "copy_first_repair_packet";
    let other_name = action_data(&other_name);
    if first["action_id"] == other_name["action_id"] {
        return Err("action_id must differ across action names sharing one command".to_string());
    }
    let no_diagnostic = action_data(&inputs_for(None));
    if first["action_id"] == no_diagnostic["action_id"] {
        return Err("action_id must differ across addressed identities".to_string());
    }
    let action_id = first["action_id"]
        .as_str()
        .ok_or_else(|| "action_id must be a string".to_string())?;
    if !action_id.starts_with("fnv1a64:") {
        return Err(format!(
            "action_id must be a config fingerprint: {action_id}"
        ));
    }
    Ok(())
}

#[test]
fn disabled_reason_is_included_only_when_disabled() -> Result<(), String> {
    let diagnostic = gap_diagnostic();
    let mut inputs = inputs_for(Some(&diagnostic));
    inputs.disabled_reason = Some(ActionDisabledReason::ClientCapabilityMissing);
    let payload = action_data(&inputs);
    if payload["disabled_reason"] != "client_capability_missing" {
        return Err(format!("disabled reason missing: {payload}"));
    }
    Ok(())
}

fn action_id_of(inputs: &ActionDataInputs<'_>) -> Result<String, String> {
    action_data(inputs)["action_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "action_id must be a string".to_string())
}

#[test]
fn action_id_ignores_title_range_message_snapshot_capability_and_disabled_reason()
-> Result<(), String> {
    let mut diagnostic = gap_diagnostic();
    let baseline = action_id_of(&inputs_for(Some(&diagnostic)))?;

    diagnostic.message = "completely different markdown **title**".to_string();
    diagnostic.range.start.line = 99;
    diagnostic.range.end.character = 3;
    let mut presentation = inputs_for(Some(&diagnostic));
    if action_id_of(&presentation)? != baseline {
        return Err("title, message, and range must not enter action_id".to_string());
    }

    presentation.input_identity = Some("input:fnv1a64:ffffffffffffffff".to_string());
    presentation.evidence_identity = Some(serde_json::json!({"snapshot_id": "attempt-9"}));
    presentation.required_client_capability = "ripr.someOtherClient";
    presentation.disabled_reason = Some(ActionDisabledReason::StaleSnapshot);
    if action_id_of(&presentation)? != baseline {
        return Err(
            "snapshot freshness, client capability, and disabled reason must not enter action_id"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn action_id_uses_canonical_gap_id_and_trims_whitespace() -> Result<(), String> {
    let mut diagnostic = gap_diagnostic();
    let baseline = action_id_of(&inputs_for(Some(&diagnostic)))?;

    if let Some(data) = diagnostic.data.as_mut().and_then(Value::as_object_mut) {
        data.insert(
            "gap_id".to_string(),
            Value::String("gap:other-producer".to_string()),
        );
        data.insert(
            "seam_id".to_string(),
            Value::String("seam-other".to_string()),
        );
        data.insert(
            "finding_id".to_string(),
            Value::String("finding-other".to_string()),
        );
    }
    if action_id_of(&inputs_for(Some(&diagnostic)))? != baseline {
        return Err(
            "lower-precedence identities must not change action_id when canonical_gap_id is present"
                .to_string(),
        );
    }

    if let Some(data) = diagnostic.data.as_mut().and_then(Value::as_object_mut) {
        data.insert(
            "canonical_gap_id".to_string(),
            Value::String("  gap:rust:pricing:threshold-boundary  ".to_string()),
        );
    }
    if action_id_of(&inputs_for(Some(&diagnostic)))? != baseline {
        return Err("canonical identity whitespace must be trimmed".to_string());
    }

    if let Some(data) = diagnostic.data.as_mut().and_then(Value::as_object_mut) {
        data.insert(
            "canonical_gap_id".to_string(),
            Value::String("gap:rust:pricing:other-boundary".to_string()),
        );
    }
    if action_id_of(&inputs_for(Some(&diagnostic)))? == baseline {
        return Err("canonical_gap_id changes must change action_id".to_string());
    }
    Ok(())
}

#[test]
fn empty_canonical_gap_id_falls_through_to_gap_id() -> Result<(), String> {
    let mut diagnostic = gap_diagnostic();
    if let Some(data) = diagnostic.data.as_mut().and_then(Value::as_object_mut) {
        data.insert(
            "canonical_gap_id".to_string(),
            Value::String("   ".to_string()),
        );
    }
    let via_gap = action_id_of(&inputs_for(Some(&diagnostic)))?;

    let mut only_gap = gap_diagnostic();
    if let Some(data) = only_gap.data.as_mut().and_then(Value::as_object_mut) {
        data.remove("canonical_gap_id");
    }
    if action_id_of(&inputs_for(Some(&only_gap)))? != via_gap {
        return Err("blank canonical_gap_id must fall through to gap_id".to_string());
    }
    Ok(())
}

#[test]
fn parse_validated_action_data_round_trips_and_rejects_cross_class_action_id() -> Result<(), String>
{
    let diagnostic = gap_diagnostic();
    let payload = action_data(&inputs_for(Some(&diagnostic)));
    let parsed = parse_validated_action_data(&payload, "ripr.copyContext")?;
    if parsed.canonical_identity() != Some("gap:rust:pricing:threshold-boundary") {
        return Err(format!(
            "parse must retain canonical identity, got {:?}",
            parsed.canonical_identity()
        ));
    }
    if parsed.input_identity.as_deref() != Some("input:fnv1a64:0123456789abcdef") {
        return Err("parse must retain instance input_identity".to_string());
    }

    let mut swapped = inputs_for(Some(&diagnostic));
    swapped.action_name = "copy_first_repair_packet";
    let other_id = action_id_of(&swapped)?;
    let mut tampered = payload;
    tampered
        .as_object_mut()
        .ok_or_else(|| "payload must be an object".to_string())?
        .insert("action_id".to_string(), Value::String(other_id));
    match parse_validated_action_data(&tampered, "ripr.copyContext") {
        Ok(_) => Err("a swapped sibling action_id must be rejected".to_string()),
        Err(error) if error.contains("does not recompute") => Ok(()),
        Err(error) => Err(format!("unexpected parse rejection: {error}")),
    }
}

#[test]
fn parse_rejects_unadvertised_action_kinds() -> Result<(), String> {
    let diagnostic = gap_diagnostic();
    let mut inputs = inputs_for(Some(&diagnostic));
    let payload = action_data(&inputs);
    parse_validated_action_data(&payload, inputs.command_id)?;

    // These substitutions preserve the inspect fingerprint. A filter
    // prefix may match emitted kinds without being emitted itself.
    for kind in ["quickfix.ripr", "quickfix.ripr.inspect.unknown"] {
        let mut tampered = payload.clone();
        tampered["action_kind"] = Value::String(kind.to_string());
        let error = parse_validated_action_data(&tampered, inputs.command_id)
            .err()
            .ok_or_else(|| format!("unadvertised action kind `{kind}` was accepted"))?;
        assert!(error.contains("unsupported action_kind"), "{error}");
    }

    // Verify already has a class mapping. A payload with a matching
    // verify fingerprint must still fail until the kind is advertised.
    inputs.action_kind = "quickfix.ripr.verify";
    let reserved = action_data(&inputs);
    let error = parse_validated_action_data(&reserved, inputs.command_id)
        .err()
        .ok_or_else(|| "reserved verify kind was accepted".to_string())?;
    assert!(error.contains("unsupported action_kind"), "{error}");
    Ok(())
}
