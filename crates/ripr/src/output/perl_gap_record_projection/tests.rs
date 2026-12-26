#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::domain::DiscriminatorShape;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, EvidenceState, ExposureClass, Finding,
    FindingCanonicalGap, LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
    SourceLocation, StageEvidence, StageState,
};
use crate::output::agent_seam_packets::{
    gap_record_packet_do_not_do, validate_agent_gap_record_packet,
};
use std::path::PathBuf;

// ──────────────────────────────────────────────────────────────────────
// Validator-parity tests (mirror typescript_packet_projection.rs:387-498).
// These prove the Perl projection's flip is driven by the shared
// validator (ADR 0019 §77-81), not a parallel Perl-specific path.
// ──────────────────────────────────────────────────────────────────────

pub(crate) fn complete_perl_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:lib_My_App_pm:8:perl_return".to_string(),
        canonical_gap: Some(FindingCanonicalGap {
            id: "gap:perl:lib/My/App.pm:My::App::discount:return_value:exact_return_assertion:return_value"
                .to_string(),
            language: "perl".to_string(),
            file: "lib/My/App.pm".to_string(),
            owner: "perl:lib/My/App.pm::My::App::discount".to_string(),
            behavior_kind: "return_value".to_string(),
            probe_kind: "exact_return_assertion".to_string(),
            normalized_discriminator: "return_value".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:lib_My_App_pm:8:perl_return".to_string()),
            location: SourceLocation::new("lib/My/App.pm", 8, 5),
            owner: None,
            family: ProbeFamily::ReturnValue,
            delta: DeltaKind::Value,
            before: Some("return $price".to_string()),
            after: Some("return $discounted".to_string()),
            expression: "return $discounted".to_string(),
            expected_sinks: vec!["return_value".to_string()],
            required_oracles: vec!["exact_return_assertion".to_string()],
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "Perl fact packet links the related test to the changed owner",
            ),
            infect: StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "Changed return value reaches the owner result",
            ),
            propagate: StageEvidence::new(
                StageState::Yes,
                Confidence::Medium,
                "Return value can propagate to Test::More assertion",
            ),
            reveal: RevealEvidence {
                observe: StageEvidence::new(
                    StageState::Yes,
                    Confidence::Medium,
                    "Related test reaches the changed owner",
                ),
                discriminate: StageEvidence::new(
                    StageState::Weak,
                    Confidence::Medium,
                    "Exact return discriminator is missing",
                ),
            },
        },
        confidence: 0.8,
        evidence: vec![
            "perl_packet_id: perl-preview:gap-return".to_string(),
            "perl_repair_kind: add_exact_return_assertion".to_string(),
            "perl_target_test_shape: Test::More exact_return_assertion".to_string(),
            "perl_suggested_test_location: t/app.t::discount_smoke".to_string(),
            "perl_suggested_assertion: assert the exact returned `return_value` value"
                .to_string(),
            "perl_verify_command: prove t/app.t".to_string(),
            "perl_receipt_command: ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id perl-gap --json".to_string(),
            "perl_confidence: medium".to_string(),
            "perl_allowed_edit_boundary: t/app.t".to_string(),
            "perl_forbidden_edit_boundary: lib/My/App.pm, badges/ripr-plus.json".to_string(),
            "perl_stop_if: perl-lsp packet status changes".to_string(),
            "perl_stop_if: related test no longer reaches owner".to_string(),
            "perl_must_not_change: do not edit Perl production code".to_string(),
            "perl_must_not_change: do not add suppressions or intent ledger entries"
                .to_string(),
            "raw_evidence_ref: leg=perl_change;file=lib/My/App.pm;line=8;kind=perl_change;source_id=change:lib/My/App.pm:8:return;owner=perl:lib/My/App.pm::My::App::discount;sample=return $discounted".to_string(),
            "raw_evidence_ref: leg=perl_oracle;file=t/app.t;line=7;kind=perl_oracle;source_id=oracle:t/app.t:7:is;owner=perl:lib/My/App.pm::My::App::discount;sample=is(discount(...), 90)".to_string(),
        ],
        missing: vec!["return_value".to_string()],
        flow_sinks: vec![],
        activation: ActivationEvidence {
            observed_values: vec![],
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "return_value".to_string(),
                reason: "Related Perl test reaches the owner but lacks an exact return discriminator".to_string(),
                flow_sink: None,
                                shape: DiscriminatorShape::Other,
                                drafted_boundary: None,
}],
        },
        stop_reasons: vec![],
        related_tests_matched_total: None,
        related_tests: vec![RelatedTest {
            name: "discount_smoke".to_string(),
            file: PathBuf::from("t/app.t"),
            line: 7,
            oracle: Some("ok(discount(...))".to_string()),
            oracle_kind: OracleKind::SmokeOnly,
            oracle_strength: OracleStrength::Weak,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: Some("Add a focused Perl assertion.".to_string()),
        language: Some(LanguageId::Perl),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

/// The GapRecord produced by `perl_gap_record_for` for the complete
/// fixture MUST pass `validate_agent_gap_record_packet`. Any future fork
/// of the logic would break this test (ADR 0019 §77-81).
#[test]
fn validator_parity_complete_finding_passes_shared_validator() {
    let finding = complete_perl_finding();
    let maybe_record = perl_gap_record_for(&finding);
    assert!(
        maybe_record.is_some(),
        "complete Perl finding must produce a GapRecord"
    );
    let record = match maybe_record {
        Some(r) => r,
        None => return,
    };
    let result = validate_agent_gap_record_packet(&record);
    assert!(
        result.is_ok(),
        "shared validator must accept complete Perl GapRecord, got: {:?}",
        result
    );
}

/// Missing verify command → projection returns None (P-verify).
#[test]
fn validator_parity_missing_verify_command_returns_none() {
    let mut finding = complete_perl_finding();
    finding
        .evidence
        .retain(|l| !l.starts_with("perl_verify_command:"));
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "missing perl_verify_command must return None (P-verify)"
    );
}

/// Missing suggested assertion → projection returns None (P-assertion).
/// (Perl has no `oracle_expected:` key like TS; `perl_suggested_assertion:`
/// is the closest required assertion evidence — the G-C analog.)
#[test]
fn validator_parity_missing_suggested_assertion_returns_none() {
    let mut finding = complete_perl_finding();
    finding
        .evidence
        .retain(|l| !l.starts_with("perl_suggested_assertion:"));
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "missing perl_suggested_assertion must return None (P-assertion)"
    );
}

/// Dynamic boundary sentinel → projection returns None (P-dynamic).
/// (Mirrors TS G-C dynamic-assertion gate; the Perl analog is the
/// `perl_dynamic_boundary: true` sentinel from the retired preview-card contract.)
#[test]
fn validator_parity_dynamic_boundary_returns_none() {
    let mut finding = complete_perl_finding();
    finding
        .evidence
        .push("perl_dynamic_boundary: true".to_string());
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "perl_dynamic_boundary sentinel must return None (P-dynamic)"
    );
}

/// Wrong language → projection returns None (P-language).
/// (Perl has no `actionability_category:` gate like TS; the language check
/// is the G-A analog for Perl.)
#[test]
fn validator_parity_wrong_language_returns_none() {
    let mut finding = complete_perl_finding();
    finding.language = Some(LanguageId::Python);
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "non-Perl language must return None (P-language)"
    );
}

/// No related tests → projection returns None (P-related-test, mirrors TS G-D).
#[test]
fn validator_parity_no_related_tests_returns_none() {
    let mut finding = complete_perl_finding();
    finding.related_tests.clear();
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "no related tests must return None (P-related-test)"
    );
}

/// Empty missing_discriminators → projection returns None (P-missing-disc,
/// mirrors TS G-E).
#[test]
fn validator_parity_no_missing_discriminators_returns_none() {
    let mut finding = complete_perl_finding();
    finding.activation.missing_discriminators.clear();
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "empty missing_discriminators must return None (P-missing-disc)"
    );
}

/// Partial packet sentinel → projection returns None (P-dynamic).
/// (Mirrors TS G-F cross-language-bridge gate; the Perl analog is the
/// `perl_packet_status: partial` sentinel from the retired preview-card contract.)
#[test]
fn validator_parity_partial_packet_returns_none() {
    let mut finding = complete_perl_finding();
    finding
        .evidence
        .push("perl_packet_status: partial".to_string());
    let record = perl_gap_record_for(&finding);
    assert!(
        record.is_none(),
        "perl_packet_status: partial sentinel must return None (P-dynamic)"
    );
}

// ──────────────────────────────────────────────────────────────────────
// Non-parity tests: pin helper behavior + the ADR 0019 invariants.
// ──────────────────────────────────────────────────────────────────────

/// `perl_receipt_command` produces the canonical `ripr receipt write`
/// shape with no curl/http (mirrors the TS receipt invariant).
#[test]
fn perl_receipt_command_is_canonical_receipt_write_shape() {
    let cmd = perl_receipt_command("gap:perl:lib/My/App.pm:discount", "prove t/app.t");
    // Host-aware quoting (#7729).
    assert!(
        cmd.starts_with(&format!(
            "ripr receipt write --gap gap:perl:lib/My/App.pm:discount --verify-command {} --status not_run --out ",
            "'prove t/app.t'"
        )),
        "receipt must be the canonical receipt write command: {cmd}"
    );
    assert!(
        cmd.contains("target/ripr/receipts/"),
        "receipt must write to target/ripr/receipts/: {cmd}"
    );
    assert!(
        !cmd.contains("curl") && !cmd.contains("http"),
        "receipt must not invoke curl/http: {cmd}"
    );
    // Slug replaces ':' and '/' with '_' (but preserves '.' so file
    // extensions like .pm stay readable).
    assert!(
        cmd.contains("gap_perl_lib_My_App.pm_discount"),
        "canonical_gap_id must be slugified in the receipt path (':' and '/' -> '_'): {cmd}"
    );
}

/// `gap_record_packet_do_not_do` (shared helper) returns the preview
/// clause for a Perl GapRecord whose `language_status != "stable"`.
/// Pins ADR 0019 §73: render via the shared helper, do not fork.
#[test]
fn must_not_change_includes_preview_clause_via_shared_function() {
    let finding = complete_perl_finding();
    let maybe_record = perl_gap_record_for(&finding);
    assert!(maybe_record.is_some(), "complete Perl finding must project");
    let record = match maybe_record {
        Some(r) => r,
        None => return,
    };
    let do_not_do = gap_record_packet_do_not_do(&record);
    assert!(
        do_not_do.iter().any(|line| line.contains("preview")),
        "shared gap_record_packet_do_not_do must include the preview clause for a Perl GapRecord: {do_not_do:?}"
    );
}

/// The complete Perl GapRecord carries the preview authority boundary —
/// never a stronger boundary (cardinal-sin guard).
#[test]
fn complete_finding_carries_preview_authority_boundary() {
    let finding = complete_perl_finding();
    let maybe_record = perl_gap_record_for(&finding);
    assert!(maybe_record.is_some(), "complete Perl finding must project");
    let record = match maybe_record {
        Some(r) => r,
        None => return,
    };
    assert_eq!(
        record.authority_boundary, PERL_AUTHORITY_BOUNDARY,
        "Perl GapRecord authority_boundary must stay preview_advisory_only"
    );
}

/// Preview Perl packets use an EvidenceState word for gap_state, not the
/// legacy `"advisory"` drift (#11880, mirror #11828 / TypeScript).
#[test]
fn complete_perl_gap_record_uses_an_evidence_state_word() {
    let maybe_record = perl_gap_record_for(&complete_perl_finding());
    assert!(maybe_record.is_some(), "complete Perl finding must project");
    let record = match maybe_record {
        Some(r) => r,
        None => return,
    };
    assert_eq!(record.gap_state, "unknown");
    assert_eq!(
        EvidenceState::parse(&record.gap_state),
        Some(EvidenceState::Unknown)
    );
}

#[test]
fn preview_projection_json_embeds_redacted_shared_gap_record() -> Result<(), String> {
    let finding = complete_perl_finding();
    let (card, record) = perl_preview_projection_for(&finding)
        .ok_or_else(|| "expected Perl preview projection".to_string())?;
    assert_eq!(card.gap_state, "actionable");
    assert!(!card.public_repair_packet);
    assert!(!card.repair_packet_ready);
    assert!(!card.agent_packet_ready);
    assert!(!card.gate_candidate);
    assert!(!card.badge_candidate);
    assert!(!card.baseline_candidate);
    assert!(!card.ripr_zero_candidate);
    assert!(!card.ripr_plus_candidate);
    assert_eq!(record.gap_state, "actionable");
    assert_eq!(record.policy_state, "not_policy_targeted");
    assert_eq!(record.authority_boundary, "preview_advisory_only");
    assert_eq!(record.receipt_command, None);
    assert!(record.command_specs.is_none());
    assert!(record.safe_gate_predicate.is_none());
    assert_eq!(
        record
            .projection_eligibility
            .get("markdown_advisory")
            .map(|projection| projection.eligible),
        Some(true)
    );
    for projection in [
        "agent_packet",
        "pr_comment",
        "gate_candidate",
        "ripr_zero_count",
        "ripr_plus_count",
    ] {
        assert_eq!(
            record
                .projection_eligibility
                .get(projection)
                .map(|projection| projection.eligible),
            Some(false),
            "{projection}"
        );
    }

    let value = perl_preview_projection_json(&finding)
        .ok_or_else(|| "expected serialized Perl preview projection".to_string())?;
    assert_eq!(value["verify"]["status"], "preview_fact_only_not_delegated");
    assert_eq!(
        value["receipt"]["status"],
        "preview_available_not_delegated"
    );
    assert!(value["receipt"]["command"].is_null());
    assert_eq!(
        value.get("gap_record"),
        Some(&serde_json::to_value(&record).map_err(|error| error.to_string())?)
    );
    assert!(value.get("allowed_edit_surface").is_none());
    assert!(value.get("forbidden_files").is_none());
    assert!(value.get("allowed_edit_boundaries").is_none());
    assert!(value.get("forbidden_edit_boundaries").is_none());
    assert!(value["receipt"].get("argv").is_none());
    Ok(())
}

#[test]
fn preview_projection_fails_closed_without_public_contract_inputs() {
    let mut missing_receipt = complete_perl_finding();
    missing_receipt
        .evidence
        .retain(|line| !line.starts_with("perl_receipt_command: "));
    assert!(perl_preview_projection_for(&missing_receipt).is_none());

    let mut missing_refs = complete_perl_finding();
    missing_refs
        .evidence
        .retain(|line| !line.starts_with("raw_evidence_ref: "));
    assert!(perl_preview_projection_for(&missing_refs).is_none());

    let mut weak_oracle = complete_perl_finding();
    weak_oracle.related_tests[0].oracle_strength = OracleStrength::None;
    weak_oracle
        .evidence
        .retain(|line| !line.starts_with("perl_current_test_evidence: "));
    assert!(perl_preview_projection_for(&weak_oracle).is_none());
}

#[test]
fn preview_projection_rejects_unsafe_or_incomplete_raw_refs() {
    for unsafe_file in [
        format!("{}:/repo/lib/My/App.pm", "C"),
        "lib\\My\\App.pm".to_string(),
        "/repo/lib/My/App.pm".to_string(),
        "../lib/My/App.pm".to_string(),
        "lib//My/App.pm".to_string(),
    ] {
        let mut finding = complete_perl_finding();
        finding.evidence = finding
            .evidence
            .into_iter()
            .map(|line| {
                if line.starts_with("raw_evidence_ref: leg=perl_change;") {
                    format!(
                        "raw_evidence_ref: leg=perl_change;file={unsafe_file};line=8;kind=perl_change;source_id=change:lib/My/App.pm:8:return;owner=perl:lib/My/App.pm::My::App::discount;sample=return $discounted"
                    )
                } else {
                    line
                }
            })
            .collect();
        assert!(
            perl_preview_projection_for(&finding).is_none(),
            "expected unsafe file path {unsafe_file} to fail closed"
        );
    }

    let mut missing_provenance = complete_perl_finding();
    missing_provenance.evidence = missing_provenance
        .evidence
        .into_iter()
        .map(|line| {
            if line.starts_with("raw_evidence_ref: leg=perl_change;") {
                "raw_evidence_ref: leg=perl_change;file=lib/My/App.pm;line=8;kind=perl_change"
                    .to_string()
            } else {
                line
            }
        })
        .collect();
    assert!(perl_preview_projection_for(&missing_provenance).is_none());
}

#[test]
fn preview_projection_preserves_csv_stop_and_boundary_lists() -> Result<(), String> {
    let mut finding = complete_perl_finding();
    finding.evidence.retain(|line| {
        !line.starts_with("perl_stop_if: ") && !line.starts_with("perl_must_not_change: ")
    });
    finding.evidence.extend([
        "perl_stop_if: packet status changes, owner relation disappears".to_string(),
        "perl_must_not_change: production code, suppressions".to_string(),
    ]);
    let (card, _) = perl_preview_projection_for(&finding)
        .ok_or_else(|| "expected complete CSV projection".to_string())?;
    assert_eq!(
        card.stop_if,
        [
            "packet status changes".to_string(),
            "owner relation disappears".to_string()
        ]
    );
    assert_eq!(
        card.must_not_change,
        ["production code".to_string(), "suppressions".to_string()]
    );
    Ok(())
}
