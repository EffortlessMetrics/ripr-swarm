#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{
    actionable_repair_route, is_preview_actionability_evidence_line, preview_actionability_for,
    preview_actionability_json_value, projected_preview_actionability_evidence,
    projected_preview_actionability_missing,
};
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, DiscriminatorShape, ExposureClass, Finding,
    LanguageId, LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, Probe,
    ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence,
    StageState, SymbolId,
};
use crate::output::gap_decision_ledger::{GapRecord, GapRepairRoute};
use std::path::PathBuf;

#[test]
fn actionable_repair_route_names_assertion_shape_not_blocked_text() {
    let record = GapRecord {
        repair_route: Some(GapRepairRoute {
            assertion_shape: Some("expect(result).toBe(50)".to_string()),
            ..GapRepairRoute::default()
        }),
        ..GapRecord::default()
    };
    let route = actionable_repair_route(Some(&record));
    // The actionable route must name the real repair action and must NOT
    // contain the blocked-case "only after ... available" phrasing
    // (RIPR-SPEC-0088 §PR8).
    assert!(
        route.contains("expect(result).toBe(50)"),
        "expected assertion shape in route, got {route:?}"
    );
    assert!(
        !route.contains("only after"),
        "actionable route must not contain blocked-case text, got {route:?}"
    );
}

/// The discriminator leads: the borrowed assertion shape is only the
/// call pattern, and the old "add or strengthen `<shape>`" wording told
/// users to keep an assertion that does not pin the change.
#[test]
fn actionable_repair_route_leads_with_the_missing_discriminator() {
    let record = GapRecord {
        repair_route: Some(GapRepairRoute {
            assertion_shape: Some("expect(parseLimit('x')).toThrow(expected)".to_string()),
            missing_discriminator: Some("throws TypeError matching 'invalid limit'".to_string()),
            ..GapRepairRoute::default()
        }),
        ..GapRecord::default()
    };
    assert_eq!(
        actionable_repair_route(Some(&record)),
        "add a focused assertion for the missing check `throws TypeError matching 'invalid limit'` in the related test, shaped like `expect(parseLimit('x')).toThrow(expected)`"
    );
}

#[test]
fn actionable_repair_route_falls_back_to_discriminator_then_generic() {
    let record = GapRecord {
        repair_route: Some(GapRepairRoute {
            missing_discriminator: Some("amount == threshold".to_string()),
            ..GapRepairRoute::default()
        }),
        ..GapRecord::default()
    };
    assert!(
        actionable_repair_route(Some(&record)).contains("amount == threshold"),
        "expected discriminator fallback"
    );
    // No repair route at all → generic, still actionable-reading.
    let generic = actionable_repair_route(None);
    assert!(generic.contains("focused assertion"), "got {generic:?}");
    assert!(!generic.contains("only after"), "got {generic:?}");
}

#[test]
fn parses_typescript_preview_actionability_strings() -> Result<(), String> {
    let finding = sample_typescript_finding();
    let actionability = preview_actionability_for(&finding)
        .ok_or_else(|| "expected structured TypeScript actionability".to_string())?;

    assert_eq!(actionability.authority_boundary, "preview_advisory_only");
    assert!(!actionability.repair_packet_ready);
    assert_eq!(actionability.gap_state, "unknown");
    assert_eq!(
        actionability.actionability_category,
        "incomplete_repair_packet"
    );
    assert_eq!(
        actionability.missing_actionability_fields,
        vec!["canonical_gap_id", "verify_command"]
    );
    assert_eq!(
        actionability.missing_graph_legs,
        vec!["verify_command", "receipt_command"]
    );
    assert_eq!(
        actionability.unlock_condition.as_deref(),
        Some("project complete repair packet fields before public projection")
    );
    assert_eq!(
        actionability.raw_evidence_refs[0].file.as_deref(),
        Some("src/lib.ts")
    );
    assert_eq!(actionability.raw_evidence_refs[0].line, Some(2));
    assert_eq!(
        actionability.raw_evidence_refs[0].source_id.as_deref(),
        Some("probe:src_lib.ts:2:typescript_preview")
    );
    assert_eq!(
        actionability.raw_evidence_refs[0].leg.as_deref(),
        Some("rust_seam")
    );
    assert_eq!(
        actionability.raw_evidence_refs[0].sample.as_deref(),
        Some("if amount >= threshold")
    );

    let value = preview_actionability_json_value(&actionability);
    assert_eq!(value["repair_packet_ready"], false);
    assert_eq!(value["raw_evidence_refs"][0]["owner"], "applyDiscount");
    assert_eq!(value["raw_evidence_refs"][0]["leg"], "rust_seam");
    assert_eq!(
        value["unlock_condition"],
        "project complete repair packet fields before public projection"
    );
    Ok(())
}

#[test]
fn ignores_non_preview_and_non_actionability_lines() {
    let mut finding = sample_typescript_finding();
    finding.language = Some(LanguageId::Rust);

    assert!(preview_actionability_for(&finding).is_none());
    assert!(is_preview_actionability_evidence_line("gap_state: unknown"));
    assert!(is_preview_actionability_evidence_line(
        "unlock_condition: add graph legs"
    ));
    assert!(!is_preview_actionability_evidence_line(
        "owner: applyDiscount"
    ));
}

#[test]
fn projected_evidence_replaces_blocked_lines_for_packet_ready_finding() -> Result<(), String> {
    let mut finding = sample_typescript_finding();
    finding
        .evidence
        .push("typescript_verify_command: jest tests/discount.test.ts".to_string());
    finding
        .evidence
        .push("typescript_oracle_observed: result".to_string());
    // The call behind `result` hits the boundary.
    finding.evidence.extend(
        [
            "typescript_oracle_local_call: applyDiscount(100, 100)",
            "typescript_oracle_evidence_ref: tests/discount.test.ts:5",
            "typescript_boundary_parameters: parameter=amount;index=0;operand=threshold;operand_index=1",
        ]
        .map(str::to_string),
    );
    finding
        .evidence
        .push("typescript_oracle_expected: 50".to_string());
    finding
        .activation
        .missing_discriminators
        .push(MissingDiscriminatorFact {
            value: "amount == threshold".to_string(),
            reason: "changed TypeScript equality-boundary lacks a concrete discriminator"
                .to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Boundary,
            drafted_boundary: None,
        });
    finding.related_tests.push(RelatedTest {
        name: "applies discount at threshold".to_string(),
        file: PathBuf::from("tests/discount.test.ts"),
        line: 5,
        oracle_strength: OracleStrength::Weak,
        oracle_kind: OracleKind::ExactValue,
        oracle: Some("expect(result).toBe(50)".to_string()),
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });
    finding.missing.push(
        "TypeScript preview actionability `unknown` / `incomplete_repair_packet`: blocked"
            .to_string(),
    );

    finding
        .missing
        .push("boundary discriminator is missing".to_string());
    finding.recommended_next_step = Some(
        "add assertion; no actionable repair packet is emitted until fields resolve".to_string(),
    );
    let render = |finding: &Finding| -> Result<serde_json::Value, String> {
        let rendered = crate::output::json::render_context_packet(
            finding,
            5,
            &crate::config::RiprConfig::default(),
            std::path::Path::new("."),
        );
        serde_json::from_str(&rendered).map_err(|err| err.to_string())
    };
    let context = render(&finding)?;
    assert_eq!(
        context["missing"],
        serde_json::json!(["boundary discriminator is missing"])
    );
    assert_eq!(
        context["missing_discriminators"][0]["value"],
        "amount == threshold"
    );
    assert_eq!(context["classification"], "weakly_exposed");
    assert_eq!(context["ripr"]["infect"], "unknown");
    assert!(
        context["recommended_next_step"]
            .as_str()
            .is_some_and(|s| s.contains("repair packet is complete"))
    );
    let mut unsupported = finding.clone();
    unsupported.language = Some(LanguageId::Rust);
    assert_eq!(
        render(&unsupported)?["missing"],
        serde_json::json!(unsupported.missing)
    );
    let mut incomplete = finding.clone();
    incomplete
        .evidence
        .retain(|s| !s.starts_with("typescript_verify_command: "));
    assert!(!preview_actionability_for(&incomplete).is_some_and(|a| a.repair_packet_ready));
    assert_eq!(
        render(&incomplete)?["missing"],
        serde_json::json!(incomplete.missing)
    );
    let mut stale = finding.clone();
    stale.source_currentness = crate::domain::SourceCurrentness::BaseDeleted;
    assert!(!preview_actionability_for(&stale).is_some_and(|a| a.repair_packet_ready));
    assert_eq!(render(&stale)?["missing"], serde_json::json!(stale.missing));

    let projected = projected_preview_actionability_evidence(&finding);
    let missing = projected_preview_actionability_missing(&finding);

    assert!(projected.contains(&"owner: applyDiscount".to_string()));
    assert!(projected.contains(&"gap_state: actionable".to_string()));
    assert!(projected.contains(&"actionability_category: complete_repair_packet".to_string()));
    assert!(
        projected
            .iter()
            .any(|line| line.starts_with("why_actionable: complete repair packet")),
        "{projected:?}"
    );
    assert!(
        projected.iter().any(|line| line.starts_with(
            "repair_action: add a focused assertion for the missing check `amount == threshold`"
        )),
        "{projected:?}"
    );
    assert!(
        projected
            .iter()
            .any(|line| line.starts_with("raw_evidence_ref: ")),
        "{projected:?}"
    );
    assert!(
        !projected.iter().any(|line| line == "gap_state: unknown"
            || line == "actionability_category: incomplete_repair_packet"
            || line.starts_with("why_not_actionable: ")
            || line.starts_with("repair_route: ")
            || line.starts_with("missing_actionability_fields: ")
            || line.starts_with("evidence_needed_to_promote: ")),
        "{projected:?}"
    );
    assert!(
        !missing
            .iter()
            .any(|line| line.starts_with("TypeScript preview actionability `")),
        "{missing:?}"
    );
    Ok(())
}

/// #4105 wrongfam end-to-end: the observed `login('alice')` input provably
/// cannot reach the `user.length == 3` boundary, so the packet must fail
/// closed (stay `incomplete_repair_packet`) and the reason must name both
/// the boundary and the non-reaching observed input.
#[test]
fn boundary_unreachable_observed_input_fails_packet_closed_with_boundary_reason()
-> Result<(), String> {
    let mut finding = sample_typescript_finding();
    finding.probe.owner = Some(SymbolId("typescript:src/auth.ts::login".to_string()));
    for line in [
        "typescript_package_root: .",
        "typescript_workspace_root: .",
        "typescript_framework_hint: jest",
        "typescript_runner_hint: npm",
        "typescript_package_confidence: high",
        "typescript_verify_command: jest tests/auth.test.ts",
        "typescript_oracle_observed: login('alice')",
        "typescript_oracle_expected: 'session-for-alice'",
        "typescript_oracle_confidence: high",
        "typescript_oracle_evidence_ref: tests/auth.test.ts:4",
    ] {
        finding.evidence.push(line.to_string());
    }
    finding
        .activation
        .missing_discriminators
        .push(MissingDiscriminatorFact {
        value: "user.length == 3".to_string(),
        reason:
            "changed TypeScript equality-boundary at line 2 lacks a concrete preview discriminator"
                .to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    });
    finding.related_tests.push(RelatedTest {
        name: "login returns session".to_string(),
        file: PathBuf::from("tests/auth.test.ts"),
        line: 4,
        oracle_strength: OracleStrength::Weak,
        oracle_kind: OracleKind::ExactValue,
        oracle: Some("expect(login('alice')).toBeGreaterThan(4)".to_string()),
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    });

    let Some(actionability) = preview_actionability_for(&finding) else {
        return Err(
            "expected structured TypeScript actionability for the wrongfam finding".to_string(),
        );
    };
    assert!(
        !actionability.repair_packet_ready,
        "the packet must fail closed when the observed input cannot reach the boundary"
    );
    assert_eq!(
        actionability.actionability_category, "incomplete_repair_packet",
        "a downgraded packet must stay incomplete"
    );
    assert!(
        actionability
            .why_not_actionable
            .contains("user.length == 3"),
        "why_not_actionable must name the unreachable boundary: {}",
        actionability.why_not_actionable
    );
    assert!(
        actionability.why_not_actionable.contains("login('alice')"),
        "why_not_actionable must name the non-reaching observed input: {}",
        actionability.why_not_actionable
    );
    Ok(())
}

fn sample_typescript_finding() -> Finding {
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib.ts:2:typescript_preview".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib.ts:2:typescript_preview".to_string()),
            location: SourceLocation::new("src/lib.ts", 2, 1),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if (amount >= threshold) {".to_string()),
            expression: "if (amount >= threshold) {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes),
            infect: stage(StageState::Unknown),
            propagate: stage(StageState::Unknown),
            reveal: RevealEvidence {
                observe: stage(StageState::Weak),
                discriminate: stage(StageState::Weak),
            },
        },
        confidence: 0.4,
        evidence: vec![
            "owner: applyDiscount".to_string(),
            "gap_state: unknown".to_string(),
            "actionability_category: incomplete_repair_packet".to_string(),
            "why_not_actionable: TypeScript preview lacks a complete repair packet contract"
                .to_string(),
            "repair_route: project canonical TypeScript repair packet fields later".to_string(),
            "missing_actionability_fields: canonical_gap_id, verify_command".to_string(),
            "missing_graph_legs: verify_command, receipt_command".to_string(),
            "unlock_condition: project complete repair packet fields before public projection"
                .to_string(),
            "evidence_needed_to_promote: canonical gap identity and verify command".to_string(),
            "raw_evidence_ref: leg=rust_seam;file=src/lib.ts;line=2;kind=typescript_preview_probe;source_id=probe:src_lib.ts:2:typescript_preview;owner=applyDiscount;sample=if amount >= threshold".to_string(),
        ],
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: Some(LanguageId::TypeScript),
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

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Low, "stage")
}
