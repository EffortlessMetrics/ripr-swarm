#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::{perl_preview_card, perl_preview_card_json, perl_preview_card_json_value};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    FindingCanonicalGap, LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind,
    OracleStrength, Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence,
    SourceLocation, StageEvidence, StageState,
};
use std::path::PathBuf;

#[test]
fn perl_preview_card_projects_public_preview_card() -> Result<(), String> {
    let finding = sample_perl_finding();
    let card = perl_preview_card(&finding).ok_or_else(|| "expected Perl card".to_string())?;

    assert_eq!(card.card_version, "perl_preview_card.v1");
    assert_eq!(card.source, "check_perl_preview");
    assert_eq!(card.language, "perl");
    assert_eq!(card.language_status, "preview");
    assert_eq!(card.authority_boundary, "preview_advisory_only");
    assert_eq!(
        card.surface_scope,
        "check_json_human_sarif_github_gap_ledger_markdown"
    );
    assert!(card.public_projection_ready);
    assert!(!card.public_repair_packet);
    assert!(!card.repair_packet_ready);
    assert!(!card.agent_packet_ready);
    assert!(!card.gate_candidate);
    assert!(!card.badge_candidate);
    assert!(!card.ripr_zero_candidate);
    assert_eq!(
        card.canonical_gap_id,
        "gap:perl:lib/My/App.pm:My::App::discount:return_value:exact_return_assertion:return_value"
    );
    assert_eq!(card.changed_owner, "perl:lib/My/App.pm::My::App::discount");
    assert_eq!(card.repair_route, "add_exact_return_assertion");
    assert_eq!(card.target_test_shape, "Test::More exact_return_assertion");
    assert_eq!(card.suggested_test_location, "t/app.t::discount_smoke");
    assert_eq!(card.verify_command, "prove t/app.t");

    let value = perl_preview_card_json_value(&card);
    let shared_value = perl_preview_card_json(&finding)
        .ok_or_else(|| "expected shared public projection".to_string())?;
    assert_eq!(shared_value, value);
    assert_eq!(
        value["surface_scope"],
        "check_json_human_sarif_github_gap_ledger_markdown"
    );
    assert_eq!(value["public_repair_packet"], false);
    assert_eq!(value["public_projection_ready"], true);
    assert_eq!(value["repair_packet_ready"], false);
    assert_eq!(value["agent_packet_ready"], false);
    assert_eq!(value["gate_candidate"], false);
    assert_eq!(value["badge_candidate"], false);
    assert_eq!(value["ripr_zero_candidate"], false);
    assert_eq!(value["verify"]["command"], "prove t/app.t");
    assert_eq!(value["verify"]["status"], "preview_fact_only_not_delegated");
    assert!(value["receipt"]["command"].is_null());
    assert_eq!(
        value["receipt"]["status"],
        "preview_available_not_delegated"
    );
    assert_eq!(value["raw_evidence_refs"][0]["file"], "lib/My/App.pm");
    assert_eq!(value["raw_evidence_refs"][0]["line"], 8);
    assert!(value.get("allowed_edit_surface").is_none());
    assert!(value.get("forbidden_files").is_none());
    assert!(value.get("allowed_edit_boundaries").is_none());
    assert!(value.get("forbidden_edit_boundaries").is_none());
    assert!(value["receipt"].get("argv").is_none());
    Ok(())
}

#[test]
fn perl_preview_card_fails_closed_without_strict_projection_inputs() {
    let mut missing_receipt = sample_perl_finding();
    missing_receipt
        .evidence
        .retain(|line| !line.starts_with("perl_receipt_command: "));
    assert!(perl_preview_card(&missing_receipt).is_none());

    let mut non_perl = sample_perl_finding();
    non_perl.language = Some(LanguageId::Python);
    assert!(perl_preview_card(&non_perl).is_none());

    let mut missing_refs = sample_perl_finding();
    missing_refs
        .evidence
        .retain(|line| !line.starts_with("raw_evidence_ref: "));
    assert!(perl_preview_card(&missing_refs).is_none());

    let mut dynamic_boundary = sample_perl_finding();
    dynamic_boundary
        .evidence
        .push("perl_dynamic_boundary: true".to_string());
    assert!(perl_preview_card(&dynamic_boundary).is_none());

    let mut partial_packet = sample_perl_finding();
    partial_packet
        .evidence
        .push("perl_packet_status: partial".to_string());
    assert!(perl_preview_card(&partial_packet).is_none());

    let mut weak_oracle = sample_perl_finding();
    weak_oracle.related_tests[0].oracle_strength = OracleStrength::None;
    weak_oracle
        .evidence
        .retain(|line| !line.starts_with("perl_current_test_evidence: "));
    assert!(perl_preview_card(&weak_oracle).is_none());
}

#[test]
fn perl_preview_card_rejects_unsafe_or_incomplete_raw_refs() {
    for unsafe_file in [
        format!("{}:/repo/lib/My/App.pm", "C"),
        "lib\\My\\App.pm".to_string(),
        "/repo/lib/My/App.pm".to_string(),
        "../lib/My/App.pm".to_string(),
        "lib//My/App.pm".to_string(),
    ] {
        let mut finding = sample_perl_finding();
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
            perl_preview_card(&finding).is_none(),
            "expected unsafe file path {unsafe_file} to fail closed"
        );
    }

    let mut missing_provenance = sample_perl_finding();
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
    assert!(perl_preview_card(&missing_provenance).is_none());
}

/// Mechanical invariant (Campaign 31 item 6): the bespoke Perl preview
/// card path — which violates ADR 0019 §83-86 (bespoke renderer + no
/// shared-validator routing) — must NEVER carry a true authority-ready
/// flag. This test guards the dormant cardinal-sin: a future edit that
/// flips `repair_packet_ready`/`agent_packet_ready`/`gate_candidate`/
/// `badge_candidate`/`ripr_zero_candidate`/`public_repair_packet` to true
/// fails this test. The card may carry `public_projection_ready` (the
/// advisory projection itself) but no authority surface. Decommissioning
/// (route through `validate_agent_gap_record_packet`) is deferred to the
/// post-Phase-B PR.
#[test]
fn perl_preview_card_advisory_only_readiness_never_flips_authority() -> Result<(), String> {
    let finding = sample_perl_finding();
    let card = perl_preview_card(&finding)
        .ok_or_else(|| "expected a preview card for the sample finding".to_string())?;
    // Every authority-ready flag must be false.
    assert!(
        !card.public_repair_packet,
        "public_repair_packet must NEVER be true on the bespoke card"
    );
    assert!(
        !card.repair_packet_ready,
        "repair_packet_ready must NEVER be true on the bespoke card"
    );
    assert!(
        !card.agent_packet_ready,
        "agent_packet_ready must NEVER be true on the bespoke card"
    );
    assert!(
        !card.gate_candidate,
        "gate_candidate must NEVER be true on the bespoke card"
    );
    assert!(
        !card.badge_candidate,
        "badge_candidate must NEVER be true on the bespoke card"
    );
    assert!(
        !card.ripr_zero_candidate,
        "ripr_zero_candidate must NEVER be true on the bespoke card"
    );
    // The advisory-source helper itself must produce all-false authority flags.
    let (
        public_projection_ready,
        public_repair_packet,
        repair_packet_ready,
        agent_packet_ready,
        gate_candidate,
        badge_candidate,
        ripr_zero_candidate,
    ) = super::advisory_only_readiness();
    assert!(public_projection_ready, "advisory projection is allowed");
    assert!(
        !public_repair_packet
            && !repair_packet_ready
            && !agent_packet_ready
            && !gate_candidate
            && !badge_candidate
            && !ripr_zero_candidate,
        "advisory_only_readiness() must return all-false authority flags"
    );
    Ok(())
}

pub(crate) fn sample_perl_finding() -> Finding {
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
            reach: stage("Perl fact packet links the related test to the changed owner"),
            infect: stage("Changed return value reaches the owner result"),
            propagate: stage("Return value can propagate to Test::More assertion"),
            reveal: RevealEvidence {
                observe: stage("Related test reaches the changed owner"),
                discriminate: stage("Exact return discriminator is missing"),
            },
        },
        confidence: 0.8,
        evidence: vec![
            "perl_packet_id: perl-preview:gap-return".to_string(),
            "perl_repair_kind: add_exact_return_assertion".to_string(),
            "perl_target_test_shape: Test::More exact_return_assertion".to_string(),
            "perl_suggested_test_location: t/app.t::discount_smoke".to_string(),
            "perl_suggested_assertion: assert the exact returned `return_value` value".to_string(),
            "perl_verify_command: prove t/app.t".to_string(),
            "perl_receipt_command: ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id perl-gap --json".to_string(),
            "perl_confidence: medium".to_string(),
            "perl_allowed_edit_boundary: t/app.t".to_string(),
            "perl_forbidden_edit_boundary: lib/My/App.pm, badges/ripr-plus.json".to_string(),
            "perl_stop_if: perl-lsp packet status changes".to_string(),
            "perl_stop_if: related test no longer reaches owner".to_string(),
            "perl_must_not_change: do not edit Perl production code".to_string(),
            "perl_must_not_change: do not add suppressions or intent ledger entries".to_string(),
            "raw_evidence_ref: leg=perl_change;file=lib/My/App.pm;line=8;kind=perl_change;source_id=change:lib/My/App.pm:8:return;owner=perl:lib/My/App.pm::My::App::discount;sample=return $discounted".to_string(),
            "raw_evidence_ref: leg=perl_oracle;file=t/app.t;line=7;kind=perl_oracle;source_id=oracle:t/app.t:7:is;owner=perl:lib/My/App.pm::My::App::discount;sample=is(discount(...), 90)".to_string(),
        ],
        missing: vec!["return_value".to_string()],
        flow_sinks: vec![],
        activation: ActivationEvidence {
            observed_values: vec![],
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "return_value".to_string(),
                reason: "Related Perl test reaches the owner but lacks an exact return discriminator"
                    .to_string(),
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
    }
}

fn stage(summary: &str) -> StageEvidence {
    StageEvidence::new(StageState::Yes, Confidence::Medium, summary)
}
