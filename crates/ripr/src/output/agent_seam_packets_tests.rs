#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

/// #11023: the hint beside "candidate value: 5 (equality boundary)" must
/// not describe an input that excludes 5.
#[test]
fn strict_boundary_hint_names_the_equality_value() {
    for (description, expected) in [
        (
            "loyalty_years > 5",
            "boundary input where loyalty_years == 5",
        ),
        ("count < limit", "boundary input where count == limit"),
        // Operands that are negative, fractional or method calls with no
        // inner spaces are still one token each.
        ("x > -5", "boundary input where x == -5"),
        ("price > 0.5", "boundary input where price == 0.5"),
        ("v.len() > 0", "boundary input where v.len() == 0"),
        // Not three whitespace tokens: kept as written (the hint stays
        // advisory and never guesses a rewrite).
        ("x>5", "boundary input where x>5"),
        ("Vec<u8>", "boundary input where Vec<u8>"),
        ("foo(a, b) > 0", "boundary input where foo(a, b) > 0"),
        // Already includes or names the equality value, or is not a simple
        // strict comparison: kept as written.
        (
            "amount >= threshold",
            "boundary input where amount >= threshold",
        ),
        (
            "amount <= threshold",
            "boundary input where amount <= threshold",
        ),
        ("unit == 0", "boundary input where unit == 0"),
        ("left != right", "boundary input where left != right"),
        ("a > b && c", "boundary input where a > b && c"),
    ] {
        let required = RequiredDiscriminator::BoundaryValue {
            description: description.to_string(),
        };
        let classified = weakly_gripped_classified();
        let hint = predicate_boundary_assertion_hint(Some(&required), &classified.evidence);
        assert_eq!(hint, expected, "{description}");
    }
    // Discriminating negative: the strict description itself must not
    // survive into the hint, because an input where `x > 5` excludes 5.
    let required = RequiredDiscriminator::BoundaryValue {
        description: "x > 5".to_string(),
    };
    let classified = weakly_gripped_classified();
    let hint = predicate_boundary_assertion_hint(Some(&required), &classified.evidence);
    assert!(!hint.contains("x > 5"), "{hint}");
}
use crate::agent::loop_commands::anchored_redirect_target;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{RelatedTestGrip, RelationReason, TestGripEvidence};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcomeCounts, AnalysisOutcomeKind,
    AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
};
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    StageEvidence, StageState, ValueContext, ValueFact,
};
use crate::repair_guidance::{GuidanceReason, GuidanceRecovery};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[test]
fn refusal_document_keeps_the_packet_envelope_with_no_packets() -> Result<(), String> {
    // #7332: a refused agent-seam-packets run parses as
    // agent-seam-packets-json — the format's own run_status/limitations
    // pair, packets_total 0, an empty packets array, and no `next` block
    // because there is no packet to act on.
    let notice = crate::core_error::CoreError::gap_ledger_unusable(
        "read gap ledger nope.json failed: missing",
    )
    .refusal_notice(&crate::config::config_error_summary);
    let rendered = render_refusal_json(&notice);
    let value: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|err| format!("parse refusal JSON: {err}"))?;
    for (pointer, expected) in [
        ("/schema_version", AGENT_SEAM_PACKET_SCHEMA_VERSION),
        ("/scope", "repo"),
        ("/run_status", "refused"),
        ("/limitations/0/category", "gap_ledger_unusable"),
        ("/limitations/0/repair_route", "analysis/gap-ledger"),
    ] {
        let actual = value.pointer(pointer).and_then(serde_json::Value::as_str);
        if actual != Some(expected) {
            return Err(format!("{pointer}: expected {expected}, got {actual:?}"));
        }
    }
    if value["packets_total"] != 0 {
        return Err(format!("packets_total must be 0: {value}"));
    }
    if value["packets"].as_array().map(Vec::len) != Some(0) {
        return Err(format!("packets must be empty: {value}"));
    }
    if value.get("next").is_some() {
        return Err(format!("a refused run must not grow a next block: {value}"));
    }
    Ok(())
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

fn complete_zero_outcome() -> Result<AnalysisOutcome, String> {
    AnalysisOutcome::new(
        AnalysisOutcomeKind::CompleteNoFindings,
        Default::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 0,
            finding_count: 0,
        },
        Vec::new(),
    )
}

fn unsupported_outcome() -> Result<AnalysisOutcome, String> {
    let recovery = AnalysisRecovery::new(AnalysisRecoveryKind::EnableLanguage, "enable")?;
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        recovery,
    );
    AnalysisOutcome::new(
        AnalysisOutcomeKind::UnsupportedInput,
        Default::default(),
        AnalysisOutcomeCounts::default(),
        vec![limitation],
    )
}

fn typed_gap_record() -> Result<GapRecord, String> {
    let mut record = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:rust:typed-packet",
              "source_currentness": "candidate_current",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/typed.rs","line":7,"owner":"typed::owner","dedupe_fingerprint":"gap:typed-packet"},
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "target_file":"tests/typed.rs",
                "related_test":"typed_boundary",
                "missing_discriminator":"value == boundary",
                "assertion_shape":"assert_eq!(value, expected)",
                "changed_behavior":"value == boundary",
                "stop_conditions":["Stop if the producer facts are unavailable."]
              },
              "verification_commands":["legacy verify display"],
              "receipt_command":"legacy receipt display",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}}
            }]}"#,
    )?
    .pop()
    .ok_or_else(|| "expected typed gap record".to_string())?;
    let verify = crate::agent::command_specs::agent_verify_command_spec(
        ".",
        "target/ripr/workflow/before with spaces/前.json",
        "target/ripr/workflow/after with spaces/後.json",
        Some("target/ripr/reports/typed packet/receipt.json"),
    );
    let receipt = crate::agent::command_specs::agent_receipt_command_spec(
        ".",
        "target/ripr/reports/typed packet/verify.json",
        "gap:rust:typed-packet/Δ",
        Some("target/ripr/receipts/typed packet/receipt.json"),
    );
    record.verification_commands = vec!["legacy verify display changed".to_string()];
    record.receipt_command = Some("legacy receipt display changed".to_string());
    record.command_specs = Some(crate::output::gap_decision_ledger::GapRecordCommandSpecs {
        verify: vec![verify],
        receipt: vec![receipt],
        regeneration: Vec::new(),
    });
    Ok(record)
}

fn typescript_gap_record(eligible: bool) -> Result<GapRecord, String> {
    crate::output::gap_decision_ledger::parse_gap_records_json(&format!(
        r#"{{"records":[{{
              "gap_id": "probe:src/pricing.ts:typescript_preview:1a2b3c4d",
              "canonical_gap_id": "gap:typescript:typescript_preview:1a2b3c4d",
              "source_currentness": "candidate_current",
              "kind":"typescript_preview_boundary",
              "language":"typescript",
              "language_status":"preview",
              "scope":"diff",
              "evidence_class":"weakly_exposed",
              "gap_state": "unknown",
              "policy_state":"preview",
              "repairability":"repairable",
              "anchor":{{"file":"src/pricing.ts","line":7,"owner":"discountedTotal","dedupe_fingerprint":"probe:src/pricing.ts:typescript_preview:1a2b3c4d"}},
              "repair_route":{{
                "route_kind":"AddBoundaryAssertion",
                "target_file":"test/pricing.test.ts",
                "related_test":"test/pricing.test.ts::discounts",
                "missing_discriminator":"subtotal == DISCOUNT_THRESHOLD",
                "assertion_shape":"expect(discountedTotal(10000)).toBe(expected)",
                "stop_conditions":["Stop if the gap record is no longer present."]
              }},
              "verification_commands":["npx --no-install vitest run test/pricing.test.ts"],
              "receipt_command":"ripr receipt write --gap-id gap:typescript:typescript_preview:1a2b3c4d",
              "projection_eligibility":{{"agent_packet":{{"eligible":{eligible},"reason":"TypeScript preview complete-contract projection"}}}}
            }}]}}"#
    ))?
    .pop()
    .ok_or_else(|| "expected a TypeScript gap record".to_string())
}

#[test]
fn typescript_gap_repair_packet_names_the_canonical_gap_as_its_seam() -> Result<(), String> {
    let record = typescript_gap_record(true)?;
    let rendered = render_gap_bound_repair_packet("before.check-findings.json", &record)?;
    let value = serde_json::from_str::<serde_json::Value>(&rendered)
        .map_err(|error| format!("packet JSON should parse: {error}"))?;
    let packet = value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing packet: {rendered}"))?;
    assert_eq!(
        packet["seam_id"],
        serde_json::json!("gap:typescript:typescript_preview:1a2b3c4d")
    );
    assert_eq!(
        packet["allowed_edit_surface"],
        serde_json::json!(["test/pricing.test.ts"])
    );
    assert_eq!(
        packet["forbidden_files"],
        serde_json::json!(["src/pricing.ts"])
    );
    assert_eq!(
        packet["recommended_test"]["file"],
        serde_json::json!("test/pricing.test.ts")
    );
    // Same builder, same envelope: the shared packet minus the seam alias.
    let shared = render_agent_gap_record_packet_json("before.check-findings.json", &record)?;
    let mut shared_value = serde_json::from_str::<serde_json::Value>(&shared)
        .map_err(|error| format!("shared packet JSON should parse: {error}"))?;
    let packet_mut = shared_value["packets"][0]
        .as_object_mut()
        .ok_or_else(|| "shared packet object".to_string())?;
    packet_mut.insert(
        "seam_id".to_string(),
        serde_json::json!("gap:typescript:typescript_preview:1a2b3c4d"),
    );
    assert_eq!(shared_value, value);
    Ok(())
}

#[test]
fn javascript_gap_repair_packet_renders_through_shared_builder() -> Result<(), String> {
    let mut record = typescript_gap_record(true)?;
    record.language = "javascript".to_string();
    let rendered = render_gap_bound_repair_packet("before.check-findings.json", &record)?;
    let value = serde_json::from_str::<serde_json::Value>(&rendered)
        .map_err(|error| format!("packet JSON should parse: {error}"))?;
    assert_eq!(
        value["packets"][0]["language"],
        serde_json::json!("javascript")
    );
    Ok(())
}

#[test]
fn typescript_gap_repair_packet_stays_fail_closed() -> Result<(), String> {
    // The shared validator is the only authority: an ineligible record
    // yields no packet.
    let refused = render_gap_bound_repair_packet("p.json", &typescript_gap_record(false)?);
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.contains("not agent-packet eligible")),
        "{refused:?}"
    );
    // A record outside the gap-bound languages never renders through this entry.
    let rust = typed_gap_record()?;
    let refused = render_gap_bound_repair_packet("p.json", &rust);
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.contains("TypeScript-family and Python gaps only")),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn outline_names_the_contents_check_not_observer_setup_for_a_ready_push() -> Result<(), String> {
    // #12711: the outline's assertion guidance agrees with the suggested
    // `_full_contents` name for a ready pushed collection, and a parked
    // route keeps its not-applicable outline.
    use crate::analysis::repair_route::marked_push_seam_for_tests;
    let ready = marked_push_seam_for_tests(SeamGripClass::WeaklyGripped);
    let outline = targeted_test_brief_outline_for_classified_seam(&ready);
    if !outline.assertion_shape.contains("full contents of `buf`")
        || outline.assertion_shape.contains("observer")
        || !outline.suggested_name.ends_with("_full_contents")
    {
        return Err(format!(
            "ready push outline: {} / {}",
            outline.suggested_name, outline.assertion_shape
        ));
    }
    let parked = marked_push_seam_for_tests(SeamGripClass::Suppressed);
    let outline = targeted_test_brief_outline_for_classified_seam(&parked);
    if !outline.is_not_applicable() || outline.assertion_shape != "not_applicable" {
        return Err(format!("parked push outline: {}", outline.assertion_shape));
    }
    Ok(())
}

#[test]
fn targeted_outline_accessor_identifies_limited_routes() {
    let limited = TargetedTestBriefOutline {
        suggested_file: "not_applicable".to_string(),
        suggested_name: "not_applicable".to_string(),
        suggested_reason: "route limited".to_string(),
        candidate_value: None,
        assertion_shape: "not_applicable".to_string(),
        assertion_drafted: false,
    };
    let actionable = TargetedTestBriefOutline {
        suggested_file: "tests/pricing.rs".to_string(),
        suggested_name: "checks_boundary".to_string(),
        suggested_reason: "ready".to_string(),
        candidate_value: None,
        assertion_shape: "assert_eq!".to_string(),
        assertion_drafted: false,
    };

    assert!(limited.is_not_applicable());
    assert!(!actionable.is_not_applicable());
}

fn boundary_seam() -> RepoSeam {
    RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
    // `discounted_total` models a module-level function (#5357).
    .with_owner_call(OwnerCallShape::Free)
}

fn seam_with(
    owner: &str,
    kind: SeamKind,
    required: RequiredDiscriminator,
    sink: ExpectedSink,
) -> RepoSeam {
    RepoSeam::new(
        "src/service.rs",
        owner,
        kind,
        7,
        14,
        "changed expression",
        required,
        sink,
    )
    .with_owner_call(OwnerCallShape::Free)
}

fn related_test_with(
    name: &str,
    oracle_kind: OracleKind,
    oracle_strength: OracleStrength,
    relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence,
) -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: name.to_string(),
        file: PathBuf::from("tests/service.rs"),
        line: 21,
        test_target: Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                name,
                std::path::Path::new("tests/service.rs"),
                21,
            ),
        ),
        oracle_kind,
        oracle_strength,
        evidence_summary: "related oracle evidence".to_string(),
        relation_reason: crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
        relation_confidence,
    }
}

fn classified_with(
    seam: RepoSeam,
    class: SeamGripClass,
    related_tests: Vec<RelatedTestGrip>,
) -> ClassifiedSeam {
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: related_tests.into_iter().map(std::sync::Arc::new).collect(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Weak),
            observe: stage(StageState::Weak),
            discriminate: stage(StageState::No),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class,
    }
}

/// A configured TypeScript-bridge observer with a Strong exact-value
/// oracle: the shape that projects a navigation-only external target.
fn external_observer_test() -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "blob copies resizable buffers".to_string(),
        file: PathBuf::from("test/js/web/fetch/blob.test.ts"),
        line: 41,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "configured TypeScript bridge exact value observer".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
    }
}

fn external_entry(test: RelatedTestGrip) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/jsc/Blob.rs",
        "Blob::from_js_without_defer_gc",
        SeamKind::PredicateBoundary,
        42,
        88,
        "array_buffer.shared || array_buffer.resizable",
        RequiredDiscriminator::BoundaryValue {
            description: "array_buffer.shared || array_buffer.resizable".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    classified_with(seam, SeamGripClass::Ungripped, vec![test])
}

/// #13203: a proposal is followed only when the packet's recommended test
/// is exactly the proposal's file; any other file, even a test surface,
/// does not match.
#[test]
fn recommended_test_matches_only_the_exact_proposed_file() {
    let entry = weakly_gripped_classified();
    assert!(recommended_test_is_the_proposed_file(
        &entry,
        Path::new("tests/pricing.rs")
    ));
    for other in [
        "tests/discounted_total.rs",
        "tests/pricing_boundary.rs",
        "src/pricing.rs",
        "",
    ] {
        assert!(
            !recommended_test_is_the_proposed_file(&entry, Path::new(other)),
            "{other:?} must not match the recommended tests/pricing.rs"
        );
    }
}

fn weakly_gripped_classified() -> ClassifiedSeam {
    let seam = boundary_seam();
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "below_threshold_has_no_discount".to_string(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 12,
            test_target: Some(
                crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                    "below_threshold_has_no_discount",
                    std::path::Path::new("tests/pricing.rs"),
                    12,
                ),
            ),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "exact value assertion".to_string(),
            relation_reason: crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        })],
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Yes),
        observed_values: vec![
            ValueFact {
                line: 12,
                text: "discounted_total(50, 100)".to_string(),
                value: "50".to_string(),
                context: ValueContext::FunctionArgument,
            }
            .into(),
        ],
        missing_discriminators: vec![MissingDiscriminatorFact {
            value: "discount_threshold (equality boundary)".to_string(),
            reason: "observed values do not include the equality-boundary case".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }],
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
        statically_contradicted_related_tests: 0,
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::WeaklyGripped,
    }
}

fn ungripped_classified() -> ClassifiedSeam {
    let seam = boundary_seam();
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::No),
        unresolved_reach_limit: None,
        activate: stage(StageState::No),
        propagate: stage(StageState::No),
        observe: stage(StageState::No),
        discriminate: stage(StageState::No),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::Ungripped,
    }
}

fn strongly_gripped_classified() -> ClassifiedSeam {
    let seam = boundary_seam();
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Yes),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::StronglyGripped,
    }
}

#[test]
fn given_weakly_gripped_boundary_seam_when_packet_is_rendered_then_missing_boundary_value_is_present()
-> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    if !json.contains("\"current_grip\": \"weakly_gripped\"") {
        return Err(format!("missing current_grip in: {json}"));
    }
    if !json.contains("\"headline_eligible\": true") {
        return Err(format!("missing headline_eligible: {json}"));
    }
    if !json.contains("discount_threshold (equality boundary)") {
        return Err(format!(
            "expected boundary value in missing_discriminators: {json}"
        ));
    }
    if !json.contains("\"missing_oracle_shape\": \"exact returned value assertion") {
        return Err(format!("expected predicate-boundary oracle shape: {json}"));
    }
    if !json.contains("\"runtime_confirmation\":") {
        return Err(format!("missing runtime_confirmation: {json}"));
    }
    if !json.contains("\"static_evidence_boundary\": \"static advisory evidence only; not runtime proof, coverage adequacy, mutation confirmation, gate approval, or merge approval.\"") {
        return Err(format!("missing static_evidence_boundary: {json}"));
    }
    Ok(())
}

#[test]
fn weakly_gripped_packet_evidence_discriminate_is_not_yes() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    if json.contains("\"discriminate\": \"yes\"") {
        return Err(format!(
            "discriminate must not be yes for weakly_gripped packet: {json}"
        ));
    }
    if !json.contains("\"discriminate\": \"weak\"") {
        return Err(format!(
            "expected reconciled weak discriminate token: {json}"
        ));
    }
    Ok(())
}

// No strongly-gripped keep-yes test at this surface: strongly-gripped
// seams are not repair-queue-visible, so packets never carry one
// (`given_strongly_gripped_seam_when_packets_are_requested_then_no_actionable_packet_is_emitted`).
// The keep-yes control lives on the repo-exposure surface
// (`json_keeps_discriminate_yes_for_strongly_gripped_seam`) and in the
// shared-token unit tests in `gap_vocabulary`.

#[test]
fn missing_discriminators_carry_value_and_reason_objects() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    if !json.contains(
        "{\"value\": \"discount_threshold (equality boundary)\", \"reason\": \"observed values do not include the equality-boundary case\"}",
    ) {
        return Err(format!(
            "expected structured missing_discriminator record in: {json}"
        ));
    }
    Ok(())
}

#[test]
fn given_opaque_seam_when_packet_is_rendered_then_task_is_inspect_static_limitation()
-> Result<(), String> {
    let mut entry = weakly_gripped_classified();
    entry.class = SeamGripClass::Opaque;
    let json = render_agent_seam_packets_json(&[entry], None);
    if !json.contains("\"task\": \"inspect_static_limitation\"") {
        return Err(format!(
            "expected task=inspect_static_limitation for opaque seam: {json}"
        ));
    }
    if !json.contains("\"current_grip\": \"opaque\"") {
        return Err(format!("missing current_grip=opaque: {json}"));
    }
    if !json.contains("\"headline_eligible\": false") {
        return Err(format!(
            "expected headline_eligible=false for opaque: {json}"
        ));
    }
    Ok(())
}

/// An external observer is shown only when its summary names the bridge and the
/// test calls the owner with high confidence and a strong oracle. Each refused
/// row differs from the accepted observer in one member.
#[test]
fn an_external_observer_needs_a_bridge_hint_and_strong_direct_evidence() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::RelationConfidence;

    for hint in ["Configured", "bridge", "binding", "FFI"] {
        let mut test = external_observer_test();
        test.evidence_summary = format!("{hint} exact value observer");
        if navigation_only_external_target_for(&external_entry(test)).is_none() {
            return Err(format!("the hint {hint:?} alone must show the observer"));
        }
    }

    let mut unhinted = external_observer_test();
    unhinted.evidence_summary = "exact value observer".to_string();
    let mut weak = external_observer_test();
    weak.oracle_strength = OracleStrength::Weak;
    let mut unsure = external_observer_test();
    unsure.relation_confidence = RelationConfidence::Medium;
    let mut indirect = external_observer_test();
    indirect.relation_reason = RelationReason::OwnerNamedTest;
    for (case, test) in [
        ("no bridge hint", unhinted),
        ("weak oracle", weak),
        ("medium confidence", unsure),
        ("no owner call", indirect),
    ] {
        if navigation_only_external_target_for(&external_entry(test)).is_some() {
            return Err(format!("{case}: the observer must not be shown"));
        }
    }
    Ok(())
}

/// The projection side of the routed extension authority: a `.mts`/`.cts`
/// observer must reach the agent brief as a navigation-only external target
/// labeled `typescript`, exactly like the `.ts` control, and a near-miss
/// suffix must project no external target at all.
///
/// `external_language_labels_cover_modern_ts_js_extensions` pins the label
/// lookup itself; this test pins what the operator actually sees. Before
/// #4116 the modern suffixes produced no label, so the projection silently
/// degraded to a generic block.
///
/// Honesty note on what is decision versus what is a pin: the label and the
/// presence-or-absence of a target are **decisions** taken from
/// `ts_js_source_kind`, and removing a suffix from that authority makes
/// these rows fail. `repair_packet_ready` is a constant in the
/// navigation-only projection, not a computed decision, so asserting it here
/// is a pin that catches someone flipping that constant — it is not
/// independent evidence that the fail-closed behaviour was evaluated.
#[test]
fn navigation_only_external_target_labels_modern_ts_js_extensions() -> Result<(), String> {
    for (extension, expected) in [
        ("ts", "typescript"),
        ("mts", "typescript"),
        ("cts", "typescript"),
        ("mjs", "javascript"),
        ("cjs", "javascript"),
    ] {
        let mut test = external_observer_test();
        test.file = PathBuf::from(format!("test/js/web/fetch/blob.test.{extension}"));
        let target = navigation_only_external_target_for(&external_entry(test))
            .ok_or_else(|| format!(".{extension} observer must project a navigation target"))?;
        if target.language != expected {
            return Err(format!(
                ".{extension} observer must publish language {expected}; got {}",
                target.language
            ));
        }
        if !target.reason.contains(expected) {
            return Err(format!(
                ".{extension} reason must name {expected}: {}",
                target.reason
            ));
        }
        if target.repair_packet_ready {
            return Err(format!(
                ".{extension} navigation-only external evidence must not be repair-ready"
            ));
        }
    }

    // Fail closed: an unknown near-miss suffix publishes no label, so no
    // navigation-only external target is invented.
    for extension in ["mtsx", "ctsx", "mjsx"] {
        let mut test = external_observer_test();
        test.file = PathBuf::from(format!("test/js/web/fetch/blob.test.{extension}"));
        if navigation_only_external_target_for(&external_entry(test)).is_some() {
            return Err(format!(
                ".{extension} is a near-miss suffix and must not project an external label"
            ));
        }
    }
    Ok(())
}

#[test]
fn external_language_related_test_excludes_entry_from_packet_queue() -> Result<(), String> {
    // Surface-level parity for the authority's cross-language gate: an
    // entry whose only related test is external-language with no Rust
    // target is cross-language-unresolved, so the queue pre-filter
    // (`repair_packet_queue_visible`) must exclude it before `task_for`
    // is ever reached.
    let mut entry = weakly_gripped_classified();
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).file =
        PathBuf::from("tests/pricing.ts");
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target = None;
    let json = render_agent_seam_packets_json(&[entry], None);
    if !json.contains("\"packets_total\": 0") {
        return Err(format!(
            "cross-language-unresolved entry must not enter the packet queue: {json}"
        ));
    }
    Ok(())
}

#[test]
fn external_language_labels_cover_modern_ts_js_extensions() -> Result<(), String> {
    // #4116: .mts/.cts must label typescript and .mjs/.cjs javascript
    // through the shared extension authority; near-misses stay
    // unlabeled. The expected labels are pinned here as a removal
    // control, not read back from the authority.
    let base_test = weakly_gripped_classified().evidence.related_tests[0]
        .as_ref()
        .clone();
    let cases = [
        ("ts", Some("typescript")),
        ("tsx", Some("typescript")),
        ("mts", Some("typescript")),
        ("cts", Some("typescript")),
        ("js", Some("javascript")),
        ("jsx", Some("javascript")),
        ("mjs", Some("javascript")),
        ("cjs", Some("javascript")),
        ("py", Some("python")),
        ("mt", None),
        ("mjsx", None),
        ("ctsx", None),
    ];

    for (extension, expected) in cases {
        let mut test = base_test.clone();
        test.file = PathBuf::from(format!("tests/pricing.{extension}"));
        let actual = external_language_for_related_test(&test);
        if actual != expected {
            return Err(format!(
                ".{extension}: expected language {expected:?}, got {actual:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn unknown_grip_classes_never_project_assertion_repair_packets() -> Result<(), String> {
    for class in [
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
        SeamGripClass::Opaque,
    ] {
        let mut entry = weakly_gripped_classified();
        entry.class = class;
        let json = render_agent_seam_packets_json(&[entry.clone()], None);
        if !json.contains("\"task\": \"inspect_static_limitation\"") {
            return Err(format!(
                "expected static-limitation task for {class:?}: {json}"
            ));
        }
        if suggested_assertion_for_classified_seam(&entry).is_some() {
            return Err(format!(
                "unexpected suggested assertion for {class:?}: {json}"
            ));
        }
    }
    Ok(())
}

#[test]
fn predicate_boundary_without_producer_fact_does_not_invent_one() -> Result<(), String> {
    let mut entry = weakly_gripped_classified();
    entry.evidence.missing_discriminators = Vec::new();
    let json = render_agent_seam_packets_json(&[entry], None);
    if json.contains("input that hits the boundary")
        || json.contains("predicate uses an equality-bearing operator")
    {
        return Err(format!(
            "presentation must not synthesize a discriminator: {json}"
        ));
    }
    Ok(())
}

#[test]
fn given_intentional_seam_when_packets_are_requested_then_no_packet_is_emitted()
-> Result<(), String> {
    let mut entry = weakly_gripped_classified();
    entry.class = SeamGripClass::Intentional;
    let json = render_agent_seam_packets_json(&[entry], None);
    if !json.contains("\"packets_total\": 0") {
        return Err(format!("intentional seam should produce no packet: {json}"));
    }
    Ok(())
}

#[test]
fn given_ungripped_seam_without_route_when_packet_is_rendered_then_task_is_inspect_static_limitation()
-> Result<(), String> {
    let json = render_agent_seam_packets_json(&[ungripped_classified()], None);
    if !json.contains("\"task\": \"inspect_static_limitation\"") {
        return Err(format!("missing task field: {json}"));
    }
    if !json.contains("\"current_grip\": \"ungripped\"") {
        return Err(format!("missing current_grip ungripped: {json}"));
    }
    Ok(())
}

#[test]
fn given_strongly_gripped_seam_when_packets_are_requested_then_no_actionable_packet_is_emitted()
-> Result<(), String> {
    let json = render_agent_seam_packets_json(&[strongly_gripped_classified()], None);
    if !json.contains("\"packets_total\": 0") {
        return Err(format!(
            "expected packets_total=0 for strongly-gripped input: {json}"
        ));
    }
    if !json.contains("\"packets\": []") {
        return Err(format!("expected empty packets array: {json}"));
    }
    Ok(())
}

#[test]
fn given_related_tests_when_packet_is_rendered_then_oracle_kind_and_strength_are_present()
-> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    for needle in [
        "\"name\": \"below_threshold_has_no_discount\"",
        "\"oracle_kind\": \"exact_value\"",
        "\"oracle_strength\": \"strong\"",
    ] {
        if !json.contains(needle) {
            return Err(format!("missing {needle:?} in: {json}"));
        }
    }
    Ok(())
}

#[test]
fn given_agent_packet_with_related_tests_when_rendered_then_relation_fields_are_emitted() {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    assert!(
        json.contains("\"relation_reason\": \"direct_owner_call\""),
        "relation_reason missing: {json}"
    );
    assert!(
        json.contains("\"relation_confidence\": \"high\""),
        "relation_confidence missing: {json}"
    );
}

#[test]
fn given_agent_packet_with_related_tests_when_rendered_then_highest_confidence_test_is_first()
-> Result<(), String> {
    // Build an evidence record with two related tests where the
    // first by file/name order is low-confidence and the second is
    // high-confidence. The renderer iterates `related_tests` in
    // order, so the *order in the vec* is what determines which
    // appears first in the packet — confirm the Vec is already
    // ranked.
    use crate::analysis::test_grip_evidence::{RelationConfidence, RelationReason};
    let mut entry = weakly_gripped_classified();
    let high = RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "z_high_confidence".to_string(),
        file: PathBuf::from("tests/zeta.rs"),
        line: 1,
        test_target: Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                "z_high_confidence",
                std::path::Path::new("tests/zeta.rs"),
                1,
            ),
        ),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    };
    let low = RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "a_low_confidence".to_string(),
        file: PathBuf::from("tests/alpha.rs"),
        line: 1,
        test_target: Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                "a_low_confidence",
                std::path::Path::new("tests/alpha.rs"),
                1,
            ),
        ),
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::None,
        evidence_summary: "no oracle in test body".to_string(),
        relation_reason: RelationReason::FixtureOwnerAffinity,
        relation_confidence: RelationConfidence::Low,
    };
    // Caller provides a ranked vec — `evidence_for_seam` always
    // emits ranked, so this mirrors the production path.
    entry.evidence.related_tests = vec![std::sync::Arc::new(high), std::sync::Arc::new(low)];

    let json = render_agent_seam_packets_json(&[entry], None);
    let high_idx = json
        .find("\"name\": \"z_high_confidence\"")
        .ok_or_else(|| "high-confidence test missing".to_string())?;
    let low_idx = json
        .find("\"name\": \"a_low_confidence\"")
        .ok_or_else(|| "low-confidence test missing".to_string())?;
    if high_idx >= low_idx {
        return Err(format!(
            "high-confidence test must render before low-confidence; \
                 high@{high_idx} low@{low_idx}"
        ));
    }
    Ok(())
}

#[test]
fn packet_v2_carries_recommended_test_candidate_values_assertion_shape_and_confidence()
-> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    for needle in [
        "\"recommended_test\": {\"name\": \"discounted_total_boundary_test\"",
        "\"file\": \"tests/pricing.rs\"",
        "\"nearest_strong_test_to_imitate\": {\"name\": \"below_threshold_has_no_discount\"",
        "\"candidate_values\": [",
        "\"value\": \"discount_threshold (equality boundary)\"",
        "\"basis\":\"seam_required_discriminator\"",
        "\"state\":\"concrete\"",
        "\"example\":\"assert_eq!(discounted_total(/* boundary input where amount >= discount_threshold */), /* expected */)\"",
        "\"confidence\": \"high\"",
    ] {
        if !json.contains(needle) {
            return Err(format!("missing v2 field {needle:?} in: {json}"));
        }
    }
    Ok(())
}

// #11551: the proof obligation is an additive advisory member; the
// actionability fields beside it are produced without reading it.
#[test]
fn packet_carries_advisory_proof_obligation_for_a_relational_boundary() -> Result<(), String> {
    let entry = weakly_gripped_classified();
    let json = render_agent_seam_packets_json(std::slice::from_ref(&entry), None);
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|error| format!("packet is JSON: {error}"))?;
    let packet = &value["packets"][0];
    let obligation = &packet["proof_obligation"];
    assert_eq!(obligation["kind"], "boundary", "{json}");
    assert_eq!(obligation["function"], packet["owner"], "{json}");
    assert_eq!(
        obligation["changed_predicate"],
        packet["changed_expression"]
    );
    assert_eq!(
        obligation["witness_inputs"].as_array().map(Vec::len),
        Some(3),
        "{json}"
    );
    assert!(
        obligation["limits"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
    );
    assert_eq!(packet["task"], task_for(&entry), "{json}");
    assert_eq!(
        packet["headline_eligible"],
        entry.class.is_headline_eligible(),
        "{json}"
    );
    Ok(())
}

#[test]
fn typed_assertion_guidance_never_emits_examples_for_non_concrete_states() -> Result<(), String> {
    let cases = [
        (
            AssertionState::Concrete,
            AssertionGuidance::Concrete {
                kind: AssertionKind::ExactReturnValue,
                example: "assert_eq!(actual, expected)".to_string(),
                basis: AssertionBasis::SeamRequiredDiscriminator,
            },
        ),
        (
            AssertionState::RequiresObserverSetup,
            AssertionGuidance::RequiresObserverSetup {
                observer_kind: ObserverKind::SideEffectSink,
                reason: GuidanceReason::ObserverNotStaticallyVisible,
            },
        ),
        (
            AssertionState::FixSiteOnly,
            AssertionGuidance::FixSiteOnly {
                reason: GuidanceReason::RouteIsInspectionOnly,
            },
        ),
        (
            AssertionState::VerificationOnly,
            AssertionGuidance::VerificationOnly {
                reason: GuidanceReason::RouteIsVerificationOnly,
            },
        ),
        (
            AssertionState::Unresolved,
            AssertionGuidance::Unresolved {
                reason: GuidanceReason::ProducerFactAbsent,
                recovery: GuidanceRecovery::InspectFixSite,
            },
        ),
        (
            AssertionState::Stale,
            AssertionGuidance::Stale {
                reason: GuidanceReason::SnapshotStale,
                refresh: GuidanceRecovery::RefreshAnalysis,
            },
        ),
    ];

    for (expected_state, guidance) in cases {
        let shape = AssertionShape::from_guidance(guidance);
        let value = assertion_guidance_json(&shape);
        if value["state"] != expected_state.as_str() {
            return Err(format!(
                "guidance state drifted: expected {}, got {}",
                expected_state.as_str(),
                value["state"]
            ));
        }
        if !value["example"].is_null() && expected_state != AssertionState::Concrete {
            return Err(format!(
                "non-concrete {} guidance emitted an example: {}",
                expected_state.as_str(),
                value
            ));
        }
    }
    Ok(())
}

#[test]
fn packet_carries_shared_evidence_record_projection() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("agent packet JSON should parse: {err}"))?;
    let packet = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing packet in: {json}"))?;
    let packet_seam_id = packet
        .get("seam_id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("missing packet seam_id in: {json}"))?;
    let record = packet
        .get("evidence_record")
        .ok_or_else(|| format!("missing packet evidence_record in: {json}"))?;
    assert_eq!(
        record
            .get("schema_version")
            .and_then(serde_json::Value::as_str),
        Some("0.1"),
        "expected evidence_record schema 0.1 in: {json}"
    );
    assert_eq!(
        record.get("seam_id").and_then(serde_json::Value::as_str),
        Some(packet_seam_id),
        "expected shared seam identity in: {json}"
    );
    assert_eq!(
        record
            .get("recommendation")
            .and_then(|recommendation| recommendation.get("assertion_shape"))
            .and_then(|shape| shape.get("kind"))
            .and_then(serde_json::Value::as_str),
        Some("exact_return_value"),
        "expected record assertion shape in: {json}"
    );
    assert!(
        json.contains("\"recommended_test\": {\"name\": \"discounted_total_boundary_test\"",),
        "top-level packet fields should remain present: {json}"
    );
    Ok(())
}

/// One document, one snapshot family (#4379). The `next` block writes the
/// workflow snapshots, so the embedded evidence record's verify specs —
/// display, canonical command, and typed spec — must read that same
/// family, and no pilot snapshot path may remain anywhere in the
/// document: an orchestrator following the typed spec would otherwise
/// verify against snapshots nothing here produces.
#[test]
fn packet_evidence_record_verify_reads_the_snapshots_the_document_writes() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    let value: serde_json::Value = serde_json::from_str(&json)
        .map_err(|err| format!("agent packet JSON should parse: {err}"))?;

    let next = value
        .get("next")
        .ok_or_else(|| format!("missing next block in: {json}"))?;
    let before = next["before_snapshot_command"]
        .as_str()
        .ok_or_else(|| format!("before_snapshot_command must be a string: {next}"))?;
    assert!(
        before.contains(WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT),
        "the document's own repair loop must write the workflow family: {before}"
    );

    let record = value
        .get("packets")
        .and_then(|packets| packets.as_array())
        .and_then(|packets| packets.first())
        .and_then(|packet| packet.get("evidence_record"))
        .ok_or_else(|| format!("missing packet evidence_record in: {json}"))?;
    let workflow = workflow_snapshot_verify_command();
    let verify = record["recommendation"]["verify_command"]
        .as_str()
        .ok_or_else(|| format!("actionable record must carry a verify command: {record}"))?;
    assert_eq!(
        verify, workflow,
        "embedded record verify must read the family the document writes"
    );
    let canonical = record["canonical_item"]["verify_command"]
        .as_str()
        .ok_or_else(|| format!("canonical verify command missing: {record}"))?;
    assert_eq!(canonical, workflow);
    let args = record["canonical_item"]["command_specs"]["verify"]["args"]
        .as_array()
        .ok_or_else(|| format!("verify command spec missing: {record}"))?;
    for family_path in [
        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
    ] {
        assert!(
            args.iter().any(|arg| arg == family_path),
            "verify spec args must read {family_path}: {args:?}"
        );
    }

    assert!(
        !json.contains("target/ripr/pilot/"),
        "document must not name the pilot snapshot family anywhere: {json}"
    );
    Ok(())
}

#[test]
fn gap_record_packet_carries_shared_repair_route_and_stop_conditions() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:pr:pricing",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:rust:pricing",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.rs","line":42,"owner":"pricing::discount","dedupe_fingerprint":"gap:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "target_file":"tests/pricing.rs",
                "related_test":"discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert_eq!(discount(100, 100), 90)",
                "changed_behavior":"amount == threshold",
                "stop_conditions":["Stop if this is baseline debt."]
              },
              "verification_commands":["cargo xtask fixtures boundary_gap"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json",
              "receipt":{"path":"target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json"},
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}},
              "authority_boundary":"Gate decision remains pass/fail authority."
            }]}"#,
    )?;
    let record = records
        .first()
        .ok_or_else(|| "expected parsed gap record".to_string())?;
    let json = render_agent_gap_record_packet_json(
        "target/ripr/reports/gap-decision-ledger.json",
        record,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("gap packet JSON should parse: {err}"))?;
    let packet = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing gap packet in: {json}"))?;

    assert_eq!(
        value.get("source").and_then(serde_json::Value::as_str),
        Some("gap_decision_ledger")
    );
    assert_eq!(
        packet.get("gap_id").and_then(serde_json::Value::as_str),
        Some("gap:pr:pricing")
    );
    assert_eq!(
        packet.get("task").and_then(serde_json::Value::as_str),
        Some("write_targeted_test")
    );
    assert_eq!(
        packet
            .get("allowed_files")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("tests/pricing.rs")
    );
    assert_eq!(
        packet
            .get("allowed_edit_surface")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("tests/pricing.rs")
    );
    assert_eq!(
        packet
            .get("forbidden_files")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("src/pricing.rs")
    );
    assert_eq!(
        packet
            .get("conflict_group")
            .and_then(serde_json::Value::as_str),
        Some("file:tests/pricing.rs")
    );
    assert_eq!(
        packet
            .get("repair_route")
            .and_then(|route| route.get("route_kind"))
            .and_then(serde_json::Value::as_str),
        Some("AddBoundaryAssertion")
    );
    assert_eq!(
        packet
            .get("verify_command")
            .and_then(serde_json::Value::as_str),
        Some("cargo xtask fixtures boundary_gap")
    );
    assert!(
        packet.get("command_specs").is_none(),
        "legacy display-only records must not synthesize machine-facing command specs: {json}"
    );
    assert_eq!(
        packet
            .get("missing_discriminator")
            .and_then(serde_json::Value::as_str),
        Some("amount == threshold")
    );
    assert_eq!(
        packet
            .get("receipt_status")
            .and_then(serde_json::Value::as_str),
        Some("available")
    );
    let must_not_change = packet
        .get("must_not_change")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("missing must_not_change boundaries in: {json}"))?;
    assert!(
        must_not_change.iter().any(|boundary| boundary.as_str()
            == Some("Do not broaden the change beyond this GapRecord and its repair route.")),
        "gap packets should expose bounded must_not_change guidance: {json}"
    );
    assert_eq!(
        packet
            .get("current_evidence_strength")
            .and_then(serde_json::Value::as_str),
        Some("predicate_boundary / actionable")
    );
    assert_eq!(
        packet
            .get("static_evidence_boundary")
            .and_then(serde_json::Value::as_str),
        Some(STATIC_EVIDENCE_BOUNDARY)
    );
    assert_eq!(
        packet
            .get("repair_card")
            .and_then(|card| card.get("source_artifact"))
            .and_then(serde_json::Value::as_str),
        Some("target/ripr/reports/gap-decision-ledger.json")
    );
    assert_eq!(
        packet
            .get("repair_card")
            .and_then(|card| card.get("missing_discriminator"))
            .and_then(serde_json::Value::as_str),
        Some("amount == threshold")
    );
    assert_eq!(
        packet
            .get("repair_card")
            .and_then(|card| card.get("current_evidence_strength"))
            .and_then(serde_json::Value::as_str),
        Some("predicate_boundary / actionable")
    );
    assert_eq!(
        packet
            .get("repair_card")
            .and_then(|card| card.get("receipt_status"))
            .and_then(serde_json::Value::as_str),
        Some("available")
    );
    assert_eq!(
        packet
            .get("repair_card")
            .and_then(|card| card.get("static_evidence_boundary"))
            .and_then(serde_json::Value::as_str),
        Some(STATIC_EVIDENCE_BOUNDARY)
    );
    assert!(
        packet.get("confidence").is_none(),
        "gap packets must not carry generic confidence: {json}"
    );
    assert_eq!(
        packet
            .get("static_evidence_boundary")
            .and_then(serde_json::Value::as_str),
        Some(STATIC_EVIDENCE_BOUNDARY),
        "gap packets should carry the typed static boundary: {json}"
    );
    assert!(
        json.contains("Stop if this is baseline debt."),
        "expected stop condition from GapRecord: {json}"
    );
    let copyable = packet
        .get("llm_guidance")
        .and_then(|guidance| guidance.get("copyable_packet"))
        .ok_or_else(|| format!("missing copyable repair packet in: {json}"))?;
    let copyable_markdown = copyable
        .get("markdown")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("missing copyable markdown in: {json}"))?;
    for heading in [
        "## Task",
        "## Context",
        "## Repair",
        "## Verification",
        "## Receipt",
        "## Stop Conditions",
        "## Do Not Do",
    ] {
        assert!(
            copyable_markdown.contains(heading),
            "copyable packet should carry {heading:?} in: {copyable_markdown}"
        );
    }
    assert!(
        copyable_markdown.contains(
            "For the `MissingBoundaryAssertion` gap `gap:pr:pricing`: Add one new test function in the allowed test region; leave existing tests unchanged."
        ),
        "copyable packet should name the task: {copyable_markdown}"
    );
    assert!(
        copyable_markdown
            .contains("- Related test anchor (leave unchanged): `discount_threshold_boundary`."),
        "copyable packet should name the related target: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Current evidence strength: predicate_boundary / actionable."),
        "copyable packet should name the current evidence strength: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains(
            "- Static evidence boundary: static advisory evidence only; not runtime proof, coverage adequacy, mutation confirmation, gate approval, or merge approval."
        ),
        "copyable packet should name the static evidence boundary: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Receipt command: `ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json`."),
        "copyable packet should name the receipt command: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains(
            "- Receipt path: target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json."
        ),
        "copyable packet should name the receipt path: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Focused proof intent: Add a focused boundary assertion in `tests/pricing.rs`: `assert_eq!(discount(100, 100), 90)`."),
        "copyable packet should name the focused proof intent: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Missing discriminator: `amount == threshold`."),
        "copyable packet should name the missing discriminator: {copyable_markdown}"
    );
    assert_eq!(
        packet["discriminator_guidance"]["state"],
        serde_json::json!("present")
    );
    assert_eq!(
        packet["repair_card"]["discriminator_guidance"]["basis"],
        serde_json::json!("activation_evidence_fact")
    );
    assert!(
        copyable_markdown.contains(
            "- Put this check in the new function: `assert_eq!(discount(100, 100), 90)`."
        ),
        "copyable packet should name the repair: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains(
            "- Add one new test function in the allowed test region; leave existing tests unchanged."
        ),
        "copyable packet should name the focused proof intent: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- cargo xtask fixtures boundary_gap"),
        "copyable packet should include verification: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Run `ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json` after verification."),
        "copyable packet should include receipt instructions: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Stop if this is baseline debt."),
        "copyable packet should include stop conditions: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains("- Allowed edit surface: tests/pricing.rs."),
        "copyable packet should include the edit cage: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains(
            "- Do not edit production code unless the focused proof exposes a real product defect."
        ),
        "copyable packet should include do-not-do guidance: {copyable_markdown}"
    );
    Ok(())
}

#[test]
fn gap_route_adjacent_prose_cannot_be_promoted_to_discriminator() -> Result<(), String> {
    for (assertion_shape, changed_behavior) in [
        (Some("assert_eq!(actual, expected)"), None),
        (None, Some("the predicate boundary moved")),
    ] {
        let route = GapRepairRoute {
            route_kind: "AddBoundaryAssertion".to_string(),
            assertion_shape: assertion_shape.map(ToString::to_string),
            changed_behavior: changed_behavior.map(ToString::to_string),
            ..GapRepairRoute::default()
        };
        let availability = discriminator_availability_for_gap_route(&route, false)?;
        let expected = DiscriminatorAvailability::NotProduced {
            reason: GuidanceReason::ProducerFactAbsent,
            recovery: GuidanceRecovery::InspectFixSite,
        };
        assert_eq!(availability, expected);
        assert_eq!(
            discriminator_gate(&route, &availability),
            DiscriminatorGate::InspectStaticLimitation
        );
        let guidance = serde_json::to_value(availability.view())
            .map_err(|error| format!("serialize guidance failed: {error}"))?;
        assert_eq!(guidance["text"], serde_json::Value::Null);
        assert_eq!(guidance["state"], serde_json::json!("not_produced"));
        assert_eq!(guidance["recovery"], serde_json::json!("inspect_fix_site"));
    }
    Ok(())
}

#[test]
fn missing_discriminator_blocks_targeted_queue_and_repair_projection() -> Result<(), String> {
    let mut record = typed_gap_record()?;
    let route = record
        .repair_route
        .as_mut()
        .ok_or_else(|| "expected typed repair route".to_string())?;
    route.missing_discriminator = None;
    route.changed_behavior = None;
    route.assertion_shape = Some("assert_eq!(value, expected)".to_string());

    let packet_json = render_agent_gap_record_packet_json("ledger.json", &record)?;
    let packet_value = serde_json::from_str::<serde_json::Value>(&packet_json)
        .map_err(|error| format!("packet JSON should parse: {error}"))?;
    let packet = packet_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing packet: {packet_json}"))?;
    assert_eq!(
        packet["task"],
        serde_json::json!("inspect_static_limitation")
    );
    assert_eq!(packet["recommended_test"]["file"], serde_json::Value::Null);
    assert_eq!(packet["recommended_test"]["name"], serde_json::Value::Null);
    assert!(
        packet["llm_guidance"]["copyable_packet"]["repair"]
            .as_array()
            .is_some_and(|repair| repair.iter().any(|line| {
                line.as_str()
                    .is_some_and(|line| line.contains("Do not write or promote a targeted test"))
            })),
        "repair card must remain inspection-only: {packet_json}"
    );

    let queue_json = render_agent_gap_record_queue_json(".", "ledger.json", &[record], "rust", 1)?;
    let queue_value = serde_json::from_str::<serde_json::Value>(&queue_json)
        .map_err(|error| format!("queue JSON should parse: {error}"))?;
    let queued = queue_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing queue packet: {queue_json}"))?;
    assert_eq!(
        queued["task"],
        serde_json::json!("inspect_static_limitation")
    );
    assert_eq!(
        queued["discriminator_guidance"]["state"],
        serde_json::json!("not_produced")
    );
    assert_eq!(queued["suggested_test_file"], serde_json::Value::Null);
    assert_eq!(queued["suggested_test_name"], serde_json::Value::Null);

    let mut inspection_record = typed_gap_record()?;
    let inspection_route = inspection_record
        .repair_route
        .as_mut()
        .ok_or_else(|| "expected inspection repair route".to_string())?;
    inspection_route.route_kind = "InspectStaticLimit".to_string();
    inspection_route.missing_discriminator = None;
    let inspection_json = render_agent_gap_record_packet_json("ledger.json", &inspection_record)?;
    let inspection_value = serde_json::from_str::<serde_json::Value>(&inspection_json)
        .map_err(|error| format!("inspection packet JSON should parse: {error}"))?;
    let inspection_packet = inspection_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing inspection packet: {inspection_json}"))?;
    assert_eq!(
        inspection_packet["task"],
        serde_json::json!("inspect_static_limitation")
    );
    assert_eq!(
        inspection_packet["recommended_test"]["file"],
        serde_json::Value::Null
    );
    assert_eq!(
        inspection_packet["recommended_test"]["name"],
        serde_json::Value::Null
    );
    assert!(
        inspection_packet["llm_guidance"]["copyable_packet"]["context"]
            .as_array()
            .is_some_and(|context| context.iter().any(|line| {
                line.as_str()
                    .is_some_and(|line| line.contains("recovery unavailable"))
            })),
        "inspection packet must preserve absent typed recovery: {inspection_json}"
    );
    Ok(())
}

#[test]
fn stale_receipt_downgrades_packet_and_queue_discriminator_authority() -> Result<(), String> {
    let mut record = typed_gap_record()?;
    record.receipt = Some(crate::output::gap_decision_ledger::GapReceipt {
        state: Some(RECEIPT_STALE.to_string()),
        ..crate::output::gap_decision_ledger::GapReceipt::default()
    });

    let packet_json = render_agent_gap_record_packet_json("ledger.json", &record)?;
    let packet_value = serde_json::from_str::<serde_json::Value>(&packet_json)
        .map_err(|error| format!("packet JSON should parse: {error}"))?;
    let packet = packet_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing packet: {packet_json}"))?;
    assert_eq!(
        packet["task"],
        serde_json::json!("inspect_static_limitation")
    );
    assert_eq!(
        packet["discriminator_guidance"]["state"],
        serde_json::json!("stale")
    );
    assert_eq!(packet["recommended_test"]["file"], serde_json::Value::Null);
    assert!(
        packet["llm_guidance"]["copyable_packet"]["repair"]
            .as_array()
            .is_some_and(|repair| repair.iter().any(|line| {
                line.as_str()
                    .is_some_and(|line| line.contains("stale analysis is refreshed"))
            })),
        "stale packet must require refresh before targeted repair: {packet_json}"
    );

    let queue_json = render_agent_gap_record_queue_json(".", "ledger.json", &[record], "rust", 1)?;
    let queue_value = serde_json::from_str::<serde_json::Value>(&queue_json)
        .map_err(|error| format!("queue JSON should parse: {error}"))?;
    let queued = queue_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing queue packet: {queue_json}"))?;
    assert_eq!(
        queued["task"],
        serde_json::json!("inspect_static_limitation")
    );
    assert_eq!(
        queued["discriminator_guidance"]["state"],
        serde_json::json!("stale")
    );
    assert_eq!(queued["suggested_test_file"], serde_json::Value::Null);
    Ok(())
}

#[test]
fn typed_gap_commands_project_from_producer_specs_and_queue() -> Result<(), String> {
    let record = typed_gap_record()?;
    let packet_json = render_agent_gap_record_packet_json("gap-ledger.json", &record)?;
    let packet_value = serde_json::from_str::<serde_json::Value>(&packet_json)
        .map_err(|err| format!("typed packet JSON should parse: {err}"))?;
    let packet = packet_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing typed packet: {packet_json}"))?;
    let typed = packet
        .get("command_specs")
        .ok_or_else(|| format!("missing producer-owned command specs: {packet_json}"))?;
    assert_eq!(typed["verify"][0]["role"], "verify");
    assert_eq!(typed["receipt"][0]["role"], "receipt");
    assert_eq!(
        typed["verify"][0]["args"][5],
        "target/ripr/workflow/before with spaces/前.json"
    );
    assert_eq!(typed["receipt"][0]["args"][7], "gap:rust:typed-packet/Δ");
    assert_eq!(packet["verify_command"], "legacy verify display changed");
    assert_eq!(packet["receipt_command"], "legacy receipt display changed");
    assert_eq!(
        packet["repair_card"]["command_specs"],
        typed.clone(),
        "repair card must use the same producer-owned typed projection"
    );

    let queue_json = render_agent_gap_record_queue_json(".", "ledger.json", &[record], "rust", 1)?;
    let queue_value = serde_json::from_str::<serde_json::Value>(&queue_json)
        .map_err(|err| format!("typed queue JSON should parse: {err}"))?;
    let queued = queue_value["packets"]
        .as_array()
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing typed queue packet: {queue_json}"))?;
    assert_eq!(queued["command_specs"], *typed);
    Ok(())
}

#[test]
fn invalid_typed_gap_command_role_is_rejected_before_projection() -> Result<(), String> {
    let mut record = typed_gap_record()?;
    record
        .command_specs
        .as_mut()
        .ok_or_else(|| "expected typed command specs".to_string())?
        .verify[0]
        .role = crate::domain::CommandRole::Receipt;
    record
        .command_specs
        .as_mut()
        .ok_or_else(|| "expected typed command specs".to_string())?
        .verify[0]
        .authority_boundary = crate::domain::CommandAuthorityBoundary::ReceiptRouteOnly;
    let error = match render_agent_gap_record_packet_json("gap-ledger.json", &record) {
        Ok(_) => return Err("role-mismatched producer command was projected".to_string()),
        Err(error) => error,
    };
    assert!(
        error.contains("command_specs.verify contains receipt role, expected verify"),
        "unexpected validation error: {error}"
    );
    Ok(())
}

#[test]
fn gap_record_packet_bounds_python_preview_to_suggested_test_file() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:python:pricing-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
              "kind":"MissingBoundaryAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.py","line":7,"owner":"calculate_discount","dedupe_fingerprint":"gap:python:pricing"},
              "evidence_ids":["evidence:python-pricing-boundary"],
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "target_file":"tests/test_pricing.py",
                "related_test":"test_calculate_discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                "changed_behavior":"if amount >= threshold:",
                "stop_conditions":[
                  "Stop if imports, fixtures, or test setup cannot call the changed owner.",
                  "Stop if adding the test appears to require a production-code edit."
                ]
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-python-pricing-boundary.targeted-test-outcome.json",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}},
              "authority_boundary":"Python repair cards are preview advisory evidence."
            }]}"#,
    )?;
    let record = records
        .first()
        .ok_or_else(|| "expected parsed Python gap record".to_string())?;
    let json = render_agent_gap_record_packet_json(
        "target/ripr/reports/python-gap-decision-ledger.json",
        record,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("gap packet JSON should parse: {err}"))?;
    let packet = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing gap packet in: {json}"))?;

    assert_eq!(
        packet.get("language").and_then(serde_json::Value::as_str),
        Some("python")
    );
    assert_eq!(
        packet
            .get("language_status")
            .and_then(serde_json::Value::as_str),
        Some("preview")
    );
    assert_eq!(
        packet
            .get("allowed_edit_surface")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("tests/test_pricing.py")
    );
    assert_eq!(
        packet
            .get("allowed_files")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("tests/test_pricing.py")
    );
    assert_eq!(
        packet
            .get("forbidden_files")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("src/pricing.py")
    );
    assert_eq!(
        packet
            .get("conflict_group")
            .and_then(serde_json::Value::as_str),
        Some("file:tests/test_pricing.py")
    );
    assert_eq!(
        packet
            .get("verify_command")
            .and_then(serde_json::Value::as_str),
        Some("pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary")
    );
    assert_eq!(
        packet
            .get("repair_card")
            .and_then(|card| card.get("authority_boundary"))
            .and_then(serde_json::Value::as_str),
        Some("Python repair cards are preview advisory evidence.")
    );
    let copyable_markdown = packet
        .get("llm_guidance")
        .and_then(|guidance| guidance.get("copyable_packet"))
        .and_then(|copyable| copyable.get("markdown"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("missing copyable markdown in: {json}"))?;
    assert!(
        copyable_markdown.contains("- Allowed edit surface: tests/test_pricing.py."),
        "copyable packet should cage Python edits to the suggested test file: {copyable_markdown}"
    );
    assert!(
        copyable_markdown.contains(
            "- Do not edit production code unless the focused proof exposes a real product defect."
        ),
        "copyable packet should preserve the production-code boundary: {copyable_markdown}"
    );
    Ok(())
}

#[test]
fn gap_record_queue_groups_python_packets_by_allowed_edit_surface() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[
            {
              "gap_id": "gap:python:pricing-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
              "kind":"MissingBoundaryAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.py","line":7,"owner":"calculate_discount"},
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "target_file":"tests/test_pricing.py",
                "related_test":"test_calculate_discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                "changed_behavior":"if amount >= threshold:"
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-python-pricing-boundary.targeted-test-outcome.json",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}}
            },
            {
              "gap_id": "gap:python:pricing-return",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:return_value:expected_discount",
              "kind":"MissingValueAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"return_value",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.py","line":8,"owner":"calculate_discount"},
              "repair_route":{
                "route_kind":"AddValueAssertion",
                "target_file":"tests/test_pricing.py",
                "related_test":"test_calculate_discount_exact_value",
                "missing_discriminator":"expected_discount",
                "assertion_shape":"assert result == expected_discount",
                "changed_behavior":"return expected_discount"
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_exact_value"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-python-pricing-return.targeted-test-outcome.json",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}}
            },
            {
              "gap_id": "gap:python:already-observed",
              "source_currentness": "candidate_current",
              "kind":"NoActionAlreadyObserved",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "gap_state":"resolved",
              "policy_state":"resolved",
              "repairability":"no_action",
              "repair_route":{"route_kind":"NoAction"},
              "verification_commands":["pytest tests/test_pricing.py"],
              "projection_eligibility":{"agent_packet":{"eligible":false,"reason":"already_observed"}}
            },
            {
              "gap_id": "gap:rust:pricing",
              "source_currentness": "candidate_current",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "repair_route":{"route_kind":"AddBoundaryAssertion","target_file":"tests/pricing.rs"},
              "verification_commands":["cargo test pricing"],
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}}
            }
          ]}"#,
    )?;

    let json = render_agent_gap_record_queue_json(
        ".",
        "target/ripr/reports/gap-decision-ledger.json",
        &records,
        "python",
        10,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("queue JSON should parse: {err}"))?;
    let packets = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("missing packets in: {json}"))?;
    assert_eq!(packets.len(), 2);
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("language_records_total"))
            .and_then(serde_json::Value::as_u64),
        Some(3)
    );
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("queue_total"))
            .and_then(serde_json::Value::as_u64),
        Some(2)
    );
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("excluded_records_total"))
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("stale_total"))
            .and_then(serde_json::Value::as_u64),
        Some(0)
    );
    let first = packets
        .first()
        .ok_or_else(|| format!("missing first packet in: {json}"))?;
    assert_eq!(
        first
            .get("suggested_test_file")
            .and_then(serde_json::Value::as_str),
        Some("tests/test_pricing.py")
    );
    assert_eq!(
        first
            .get("forbidden_files")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("src/pricing.py")
    );
    assert_eq!(
        first
            .get("conflict_group")
            .and_then(serde_json::Value::as_str),
        Some("file:tests/test_pricing.py")
    );
    assert_eq!(
        first
            .get("conflict_group_size")
            .and_then(serde_json::Value::as_u64),
        Some(2)
    );
    assert_eq!(
        first
            .get("staleness_status")
            .and_then(serde_json::Value::as_str),
        Some("not_evaluated")
    );
    assert_eq!(
        first
            .get("packet_command_args")
            .and_then(serde_json::Value::as_array)
            .and_then(|args| args.get(1))
            .and_then(serde_json::Value::as_str),
        Some("agent")
    );
    let conflict_group = value
        .get("conflict_groups")
        .and_then(serde_json::Value::as_array)
        .and_then(|groups| groups.first())
        .ok_or_else(|| format!("missing conflict group in: {json}"))?;
    assert_eq!(
        conflict_group
            .get("conflict_group")
            .and_then(serde_json::Value::as_str),
        Some("file:tests/test_pricing.py")
    );
    assert_eq!(
        conflict_group
            .get("size")
            .and_then(serde_json::Value::as_u64),
        Some(2)
    );
    assert!(
        json.contains(
            "is not agent-packet eligible: a test already observes this gap, so there is no repair to drive"
        ),
        "queue should explain excluded no-action records in user terms: {json}"
    );
    Ok(())
}

#[test]
fn gap_record_queue_marks_receipt_closed_python_packets_stale() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:python:pricing-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
              "kind":"MissingBoundaryAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.py","line":7,"owner":"calculate_discount"},
              "repair_route":{
                "route_kind":"StrengthenExistingTest",
                "target_file":"tests/test_pricing.py",
                "related_test":"test_calculate_discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                "changed_behavior":"if amount >= threshold:"
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-python-pricing-boundary.targeted-test-outcome.json",
              "receipt":{"state":"receipt_found","movement":"resolved","path":"target/ripr/receipts/gap-python-pricing-boundary.targeted-test-outcome.json"},
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}}
            }]}"#,
    )?;

    let json = render_agent_gap_record_queue_json(
        ".",
        "target/ripr/reports/gap-decision-ledger.json",
        &records,
        "python",
        10,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("queue JSON should parse: {err}"))?;
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("stale_total"))
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    let packet = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing packet in: {json}"))?;
    assert_eq!(
        packet
            .get("queue_state")
            .and_then(serde_json::Value::as_str),
        Some("blocked_stale")
    );
    assert_eq!(
        packet
            .get("staleness_status")
            .and_then(serde_json::Value::as_str),
        Some("stale")
    );
    assert!(
        packet
            .get("staleness_reason")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|reason| reason.contains("already closed")),
        "stale packet should explain the closed receipt: {json}"
    );
    assert!(
        json.contains("do not assign packets with queue_state=blocked_stale"),
        "queue should tell schedulers not to assign stale packets: {json}"
    );
    Ok(())
}

#[test]
fn gap_record_queue_marks_stale_receipt_states_python_packets_stale() -> Result<(), String> {
    for (state, reason_fragment) in [
        (RECEIPT_STALE, "receipt state is stale"),
        (RECEIPT_GAP_MISMATCH, "different gap"),
    ] {
        let ledger = r#"{"records":[{
              "gap_id": "gap:python:pricing-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
              "kind":"MissingBoundaryAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.py","line":7,"owner":"calculate_discount"},
              "repair_route":{
                "route_kind":"StrengthenExistingTest",
                "target_file":"tests/test_pricing.py",
                "related_test":"test_calculate_discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                "changed_behavior":"if amount >= threshold:"
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_threshold_boundary"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-python-pricing-boundary.targeted-test-outcome.json",
              "receipt":{"state":"__RECEIPT_STATE__","movement":"unchanged","path":"target/ripr/receipts/gap-python-pricing-boundary.targeted-test-outcome.json"},
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}}
            }]}"#
        .replace("__RECEIPT_STATE__", state);
        let records = crate::output::gap_decision_ledger::parse_gap_records_json(&ledger)?;

        let json = render_agent_gap_record_queue_json(
            ".",
            "target/ripr/reports/gap-decision-ledger.json",
            &records,
            "python",
            10,
        )?;
        let value = serde_json::from_str::<serde_json::Value>(&json)
            .map_err(|err| format!("queue JSON should parse: {err}"))?;
        assert_eq!(
            value
                .get("summary")
                .and_then(|summary| summary.get("stale_total"))
                .and_then(serde_json::Value::as_u64),
            Some(1),
            "state {state} should count as stale: {json}"
        );
        let packet = value
            .get("packets")
            .and_then(serde_json::Value::as_array)
            .and_then(|packets| packets.first())
            .ok_or_else(|| format!("missing packet in: {json}"))?;
        assert_eq!(
            packet
                .get("queue_state")
                .and_then(serde_json::Value::as_str),
            Some("blocked_stale"),
            "state {state} should block assignment: {json}"
        );
        assert_eq!(
            packet
                .get("staleness_status")
                .and_then(serde_json::Value::as_str),
            Some("stale"),
            "state {state} should be stale: {json}"
        );
        assert!(
            packet
                .get("staleness_reason")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|reason| reason.contains(reason_fragment)),
            "state {state} should explain the stale reason with {reason_fragment:?}: {json}"
        );
    }
    Ok(())
}

#[test]
fn gap_record_queue_wrong_root_blocks_packets() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:python:pricing-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
              "kind":"MissingBoundaryAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "authority_boundary":"preview_static_advisory",
              "anchor":{"file":"src/pricing.py","line":42,"owner":"calculate_discount","dedupe_fingerprint":"gap:python:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"StrengthenExistingTest",
                "related_test":"tests/test_pricing.py::test_calculate_discount_smoke",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                "changed_behavior":"amount >= threshold",
                "stop_conditions":["Stop if expected value is ambiguous."]
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_smoke"]
            }]}"#,
    )?;

    let json = render_agent_gap_record_queue_wrong_root_json(
        "fixtures/python/current",
        "target/ripr/reports/gap-decision-ledger.json",
        "fixtures/python/other",
        Some("unix_ms:1778240100000"),
        &records,
        "python",
        10,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("queue JSON should parse: {err}"))?;
    assert_eq!(
        value.get("status").and_then(serde_json::Value::as_str),
        Some("blocked")
    );
    assert_eq!(
        value
            .get("blocker")
            .and_then(|blocker| blocker.get("kind"))
            .and_then(serde_json::Value::as_str),
        Some("wrong_root")
    );
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("returned"))
            .and_then(serde_json::Value::as_u64),
        Some(0)
    );
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("blocked_records_total"))
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    let packets = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("missing packets in: {json}"))?;
    assert!(
        packets.is_empty(),
        "wrong-root queue emitted packets: {json}"
    );
    assert!(
        json.contains("do not assign packets from a gap ledger generated for a different root"),
        "wrong-root queue should carry a scheduler stop rule: {json}"
    );
    Ok(())
}

#[test]
fn gap_record_queue_missing_root_blocks_packets() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:python:pricing-boundary",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:python:src/pricing.py:calculate_discount:predicate_boundary:predicate:amount>=threshold",
              "kind":"MissingBoundaryAssertion",
              "language":"python",
              "language_status":"preview",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "authority_boundary":"preview_static_advisory",
              "anchor":{"file":"src/pricing.py","line":42,"owner":"calculate_discount","dedupe_fingerprint":"gap:python:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"StrengthenExistingTest",
                "related_test":"tests/test_pricing.py::test_calculate_discount_smoke",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert calculate_discount(amount=threshold, threshold=threshold) == expected_discount",
                "changed_behavior":"amount >= threshold",
                "stop_conditions":["Stop if expected value is ambiguous."]
              },
              "verification_commands":["pytest tests/test_pricing.py::test_calculate_discount_smoke"]
            }]}"#,
    )?;

    let json = render_agent_gap_record_queue_missing_root_json(
        "fixtures/python/current",
        "target/ripr/reports/gap-decision-ledger.json",
        Some("unix_ms:1778240100000"),
        &records,
        "python",
        10,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("queue JSON should parse: {err}"))?;
    assert_eq!(
        value.get("status").and_then(serde_json::Value::as_str),
        Some("blocked")
    );
    assert_eq!(
        value
            .get("blocker")
            .and_then(|blocker| blocker.get("kind"))
            .and_then(serde_json::Value::as_str),
        Some("missing_root")
    );
    assert_eq!(
        value
            .get("inputs")
            .and_then(|inputs| inputs.get("gap_ledger_root")),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        value
            .get("summary")
            .and_then(|summary| summary.get("blocked_records_total"))
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert!(
        value
            .get("packets")
            .and_then(serde_json::Value::as_array)
            .is_some_and(Vec::is_empty),
        "missing-root queue emitted packets: {json}"
    );
    assert!(
        json.contains("do not assign packets from a gap ledger without root provenance"),
        "missing-root queue should carry a scheduler stop rule: {json}"
    );
    Ok(())
}

#[test]
fn gap_record_packet_uses_path_like_related_test_as_allowed_edit_surface() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:pr:pricing",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:rust:pricing",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.rs","line":42,"owner":"pricing::discount","dedupe_fingerprint":"gap:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "related_test":"tests/pricing.rs::discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert_eq!(discount(100, 100), 90)",
                "changed_behavior":"amount == threshold",
                "stop_conditions":["Stop if this is baseline debt."]
              },
              "verification_commands":["cargo xtask fixtures boundary_gap"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}},
              "authority_boundary":"Gate decision remains pass/fail authority."
            }]}"#,
    )?;
    let record = records
        .first()
        .ok_or_else(|| "expected parsed gap record".to_string())?;
    let json = render_agent_gap_record_packet_json(
        "target/ripr/reports/gap-decision-ledger.json",
        record,
    )?;
    let value = serde_json::from_str::<serde_json::Value>(&json)
        .map_err(|err| format!("gap packet JSON should parse: {err}"))?;
    let packet = value
        .get("packets")
        .and_then(serde_json::Value::as_array)
        .and_then(|packets| packets.first())
        .ok_or_else(|| format!("missing gap packet in: {json}"))?;

    assert_eq!(
        packet
            .get("allowed_edit_surface")
            .and_then(serde_json::Value::as_array)
            .and_then(|files| files.first())
            .and_then(serde_json::Value::as_str),
        Some("tests/pricing.rs")
    );
    assert_eq!(
        packet
            .get("conflict_group")
            .and_then(serde_json::Value::as_str),
        Some("file:tests/pricing.rs")
    );
    Ok(())
}

#[test]
fn gap_record_packet_rejects_missing_allowed_edit_surface() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:no-edit-surface",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:rust:no-edit-surface",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.rs","line":42,"owner":"pricing::discount","dedupe_fingerprint":"gap:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "related_test":"discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert_eq!(discount(100, 100), 90)",
                "changed_behavior":"amount == threshold"
              },
              "verification_commands":["cargo xtask fixtures boundary_gap"],
              "receipt_command":"ripr outcome --before target/ripr/workflow/before.json --after target/ripr/workflow/after.json --out target/ripr/receipts/gap-pr-pricing.targeted-test-outcome.json",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}},
              "authority_boundary":"Gate decision remains pass/fail authority."
            }]}"#,
    )?;
    let record = records
        .first()
        .ok_or_else(|| "expected parsed gap record".to_string())?;
    assert_eq!(
        render_agent_gap_record_packet_json("gap-ledger.json", record),
        Err("requires allowed_edit_surface".to_string())
    );
    Ok(())
}

/// A workspace root holding the files a repair packet names: the probe
/// anchor (`src/pricing.rs`, 42+ lines) and the edit surface
/// (`tests/pricing.rs`). Forged-record negatives run against this root so a
/// refusal names the forged field, not a missing fixture.
fn repair_packet_root() -> Result<(std::path::PathBuf, impl FnOnce()), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("ripr-repair-packet-{stamp}-{}", std::process::id()));
    for (relative, contents) in [
        (
            "src/pricing.rs",
            (1..=50)
                .map(|line| format!("// line {line}\n"))
                .collect::<String>(),
        ),
        (
            "tests/pricing.rs",
            "#[test]\nfn discount_threshold_boundary() {}\n".to_string(),
        ),
    ] {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|error| format!("mkdir: {error}"))?;
        std::fs::write(&path, contents).map_err(|error| format!("write: {error}"))?;
    }
    let cleanup_root = root.clone();
    let cleanup = move || {
        let _ = std::fs::remove_dir_all(&cleanup_root);
    };
    Ok((root, cleanup))
}

fn repair_ready_pricing_record() -> Result<GapRecord, String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:pr:pricing",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:rust:pricing",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.rs","line":42,"owner":"pricing::discount","dedupe_fingerprint":"gap:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "related_test":"tests/pricing.rs::discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert_eq!(discount(100, 100), 90)",
                "changed_behavior":"amount == threshold",
                "stop_conditions":["Stop if this is baseline debt."]
              },
              "verification_commands":["cargo test tests/pricing.rs"],
              "receipt_command":"ripr receipt write --gap gap:rust:pricing --out target/ripr/receipts/gap-pr-pricing.json",
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}},
              "authority_boundary":"Gate decision remains pass/fail authority."
            }]}"#,
    )?;
    records
        .into_iter()
        .next()
        .ok_or_else(|| "expected parsed gap record".to_string())
}

#[test]
fn repair_packet_ready_record_resolves_in_the_workspace() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let record = repair_ready_pricing_record()?;
        validate_agent_gap_record_repair_packet(&record, &root)
            .map_err(|error| format!("control: the complete packet must start: {error}"))?;
        assert!(matches!(
            validate_agent_gap_record_packet_classified(&record)?,
            PacketReadiness::RepairReady
        ));
        Ok(())
    })();
    cleanup();
    proof
}

#[test]
fn repair_packet_rejects_garbage_verify_command() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let mut record = repair_ready_pricing_record()?;
        record.verification_commands = vec!["echo hi".to_string()];
        let error = match validate_agent_gap_record_repair_packet(&record, &root) {
            Ok(()) => return Err("a constant verify command must not start a repair".to_string()),
            Err(error) => error,
        };
        assert!(
            error.contains("does not target the allowed edit surface"),
            "unexpected refusal: {error}"
        );
        // The structural packet still renders: repair refusal is a start
        // authority, not a render authority.
        validate_agent_gap_record_packet(&record)
            .map_err(|error| format!("structural packet must still render: {error}"))?;
        Ok(())
    })();
    cleanup();
    proof
}

/// Every Python and TypeScript record names its preview tier as a static
/// limit. That is a disclosure, so it must not stop a bounded repair; any
/// other limit still must.
#[test]
fn repair_packet_starts_with_a_preview_tier_and_refuses_a_real_limit() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        for kind in ["python_preview", "typescript_preview"] {
            let mut record = repair_ready_pricing_record()?;
            record.static_limit_kind = Some(kind.to_string());
            record.static_limits = vec![serde_json::json!({"kind": format!("{kind}_limit")})];
            validate_agent_gap_record_repair_packet(&record, &root)
                .map_err(|error| format!("{kind} must still start: {error}"))?;
        }
        let mut limited = repair_ready_pricing_record()?;
        limited.static_limit_kind = Some("unresolved_test_boundary".to_string());
        let mut limited_entry = repair_ready_pricing_record()?;
        limited_entry.static_limit_kind = Some("python_preview".to_string());
        limited_entry.static_limits = vec![serde_json::json!({"kind": "unresolved_test_boundary"})];
        for record in [limited, limited_entry] {
            let error = match validate_agent_gap_record_repair_packet(&record, &root) {
                Ok(()) => return Err("a blocking static limit must not start".to_string()),
                Err(error) => error,
            };
            assert!(
                error.contains("static limits block"),
                "unexpected refusal: {error}"
            );
        }
        Ok(())
    })();
    cleanup();
    proof
}

/// `python -m unittest` and `manage.py test` name a module, not a path.
#[test]
fn a_python_module_selector_names_its_test_file() {
    let surface = "tests/test_risk.py";
    for command in [
        "python -m unittest tests.test_risk.RiskTests.test_high",
        "python manage.py test tests.test_risk",
        "python -m pytest tests/test_risk.py::test_high",
    ] {
        assert!(text_names_surface(command, surface), "{command}");
    }
    for command in [
        "python -m unittest tests.test_risky.RiskTests.test_high",
        "python -m unittest other.tests.test_risk.RiskTests",
        "python -m unittest",
        "echo hi",
    ] {
        assert!(!text_names_surface(command, surface), "{command}");
    }
    let quoted = "python -m pytest 'it'\\''s/test_risk.py::test_high'";
    assert!(text_names_surface(quoted, "it's/test_risk.py"));
    assert!(!text_names_surface(quoted, "its/test_risk.py"));
    assert!(text_names_surface(
        "python -m unittest 'it'\\''s.test_risk.RiskTests.test_high'",
        "it's/test_risk.py"
    ));
    assert!(!text_names_surface(
        "cargo test tests.pricing",
        "tests/pricing.rs"
    ));
}

/// A gap id carries its source path, so the receipt display quotes an
/// apostrophe in it. Another gap's quoted id still does not bind.
#[test]
fn repair_packet_binds_a_receipt_that_quotes_an_apostrophe() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let mut record = repair_ready_pricing_record()?;
        record.canonical_gap_id = "gap:python:o'neil/core.py:fee".to_string();
        record.receipt_command =
            Some("ripr receipt write --gap 'gap:python:o'\\''neil/core.py:fee'".to_string());
        validate_agent_gap_record_repair_packet(&record, &root)
            .map_err(|error| format!("a quoted gap id must bind: {error}"))?;
        record.receipt_command =
            Some("ripr receipt write --gap 'gap:python:o'\\''hara/core.py:fee'".to_string());
        assert!(
            validate_agent_gap_record_repair_packet(&record, &root).is_err(),
            "another gap's receipt must not bind"
        );
        Ok(())
    })();
    cleanup();
    proof
}

/// Producers spell a literal `%` in the anchor as `%25`. A decoded name is
/// still held inside the workspace.
#[test]
fn repair_packet_opens_the_decoded_anchor_file() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        std::fs::write(root.join("src/a%b.rs"), "// line\n".repeat(50))
            .map_err(|error| format!("write: {error}"))?;
        let mut record = repair_ready_pricing_record()?;
        for (file, starts) in [
            ("src/a%25b.rs", true),
            ("src/missing%25.rs", false),
            ("%2E%2E/pricing.rs", false),
        ] {
            if let Some(anchor) = record.anchor.as_mut() {
                anchor.file = Some(file.to_string());
            }
            let result = validate_agent_gap_record_repair_packet(&record, &root);
            assert_eq!(result.is_ok(), starts, "{file}: {result:?}");
        }
        Ok(())
    })();
    cleanup();
    proof
}

/// A nested project's verify command names the test relative to `verify_cwd`.
#[test]
fn repair_packet_binds_a_nested_verify_command_through_its_own_directory() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let mut record = repair_ready_pricing_record()?;
        record.verification_commands = vec!["(cd tests && cargo test pricing.rs)".to_string()];
        assert!(
            validate_agent_gap_record_repair_packet(&record, &root).is_err(),
            "a relative name needs a recorded directory"
        );
        record.verify_cwd = Some("other".to_string());
        assert!(
            validate_agent_gap_record_repair_packet(&record, &root).is_err(),
            "another project's directory must not bind the surface"
        );
        record.verify_cwd = Some("tests".to_string());
        validate_agent_gap_record_repair_packet(&record, &root)
            .map_err(|error| format!("the nested command names the surface: {error}"))?;
        record.verification_commands = vec!["(cd tests && echo hi)".to_string()];
        assert!(
            validate_agent_gap_record_repair_packet(&record, &root).is_err(),
            "a command that names no surface must not bind"
        );
        Ok(())
    })();
    cleanup();
    proof
}

#[test]
fn repair_packet_rejects_nonexistent_allowed_edit_surface() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let mut record = repair_ready_pricing_record()?;
        if let Some(route) = record.repair_route.as_mut() {
            route.related_test = Some("tests/no_such_test.rs::missing".to_string());
            route.target_file = None;
        }
        record.verification_commands = vec!["cargo test tests/no_such_test.rs".to_string()];
        let error = match validate_agent_gap_record_repair_packet(&record, &root) {
            Ok(()) => return Err("a nonexistent surface must not start a repair".to_string()),
            Err(error) => error,
        };
        assert!(
            error.contains("does not resolve"),
            "unexpected refusal: {error}"
        );
        Ok(())
    })();
    cleanup();
    proof
}

#[test]
fn repair_packet_rejects_forged_eligible_inspection_record() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        // A hand-built record that self-asserts eligibility on an
        // InspectStaticLimit route: the structural packet renders
        // (inspection-only), but the repair gate refuses.
        let mut record = repair_ready_pricing_record()?;
        record.repairability = "not_repairable".to_string();
        if let Some(route) = record.repair_route.as_mut() {
            route.route_kind = "InspectStaticLimit".to_string();
        }
        record.static_limit_kind = Some("unresolved_test_boundary".to_string());
        assert!(matches!(
            validate_agent_gap_record_packet_classified(&record)?,
            PacketReadiness::InspectionOnly { .. }
        ));
        validate_agent_gap_record_packet(&record)
            .map_err(|error| format!("inspection packet must still render: {error}"))?;
        let error = match validate_agent_gap_record_repair_packet(&record, &root) {
            Ok(()) => return Err("an inspection-only record must not start a repair".to_string()),
            Err(error) => error,
        };
        assert!(
            error.contains("inspect-only") || error.contains("InspectStaticLimit"),
            "unexpected refusal: {error}"
        );
        assert!(
            error.contains("next step: inspect the changed line, add the test by hand"),
            "an inspection-only refusal must name the manual step: {error}"
        );
        Ok(())
    })();
    cleanup();
    proof
}

#[test]
fn repair_packet_rejects_stale_source_currentness() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let mut record = repair_ready_pricing_record()?;
        record.source_currentness = None;
        // Authority projections already require candidate-current sources,
        // so the structural packet refuses first; the repair gate keeps its
        // own explicit currentness check as a second bar. Either way no
        // start: assert the refusal names eligibility or currentness.
        let error = match validate_agent_gap_record_repair_packet(&record, &root) {
            Ok(()) => {
                return Err("a record with no currentness must not start a repair".to_string());
            }
            Err(error) => error,
        };
        assert!(
            error.contains("agent-packet eligible") || error.contains("candidate_current"),
            "unexpected refusal: {error}"
        );
        Ok(())
    })();
    cleanup();
    proof
}

#[test]
fn repair_packet_rejects_anchor_past_end_of_file() -> Result<(), String> {
    let (root, cleanup) = repair_packet_root()?;
    let proof = (|| -> Result<(), String> {
        let mut record = repair_ready_pricing_record()?;
        if let Some(anchor) = record.anchor.as_mut() {
            anchor.line = Some(5000);
        }
        let error = match validate_agent_gap_record_repair_packet(&record, &root) {
            Ok(()) => return Err("an out-of-range anchor must not start a repair".to_string()),
            Err(error) => error,
        };
        assert!(error.contains("anchor"), "unexpected refusal: {error}");
        assert!(
            error.ends_with(
                "next step: save the change, rerun `ripr check` and use the start command it prints"
            ),
            "a stale record's refusal must send the reader back to check: {error}"
        );
        Ok(())
    })();
    cleanup();
    proof
}

#[test]
fn gap_record_packet_rejects_missing_receipt_command() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:missing-receipt",
              "source_currentness": "candidate_current",
              "canonical_gap_id":"gap:rust:missing-receipt",
              "kind":"MissingBoundaryAssertion",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "evidence_class":"predicate_boundary",
              "gap_state":"actionable",
              "policy_state":"new",
              "repairability":"repairable",
              "anchor":{"file":"src/pricing.rs","line":42,"owner":"pricing::discount","dedupe_fingerprint":"gap:pricing"},
              "evidence_ids":["evidence:pricing-boundary"],
              "repair_route":{
                "route_kind":"AddBoundaryAssertion",
                "target_file":"tests/pricing.rs",
                "related_test":"discount_threshold_boundary",
                "missing_discriminator":"amount == threshold",
                "assertion_shape":"assert_eq!(discount(100, 100), 90)",
                "changed_behavior":"amount == threshold"
              },
              "verification_commands":["cargo xtask fixtures boundary_gap"],
              "projection_eligibility":{"agent_packet":{"eligible":true,"reason":"bounded repair route"}},
              "authority_boundary":"Gate decision remains pass/fail authority."
            }]}"#,
    )?;
    let record = records
        .first()
        .ok_or_else(|| "expected parsed gap record".to_string())?;
    assert_eq!(
        render_agent_gap_record_packet_json("gap-ledger.json", record),
        Err("requires nonblank receipt_command".to_string())
    );
    Ok(())
}

/// #15302: a record whose verify command is relative to a nested project
/// keeps the raw command next to `verify_cwd`, and every copyable or prose
/// form runs it from that directory.
#[cfg(not(windows))]
#[test]
fn gap_record_packet_and_queue_run_a_nested_verify_command_from_its_directory() -> Result<(), String>
{
    let raw = "python -m pytest tests/test_price.py::test_discount";
    let rooted = "(cd -- py && python -m pytest tests/test_price.py::test_discount)";
    let record = GapRecord {
        verification_commands: vec![raw.to_string()],
        verify_cwd: Some("py".to_string()),
        command_specs: None,
        ..typed_gap_record()?
    };
    let packet = render_agent_gap_record_packet_json("gap-ledger.json", &record)?;
    let envelope: Value =
        serde_json::from_str(&packet).map_err(|error| format!("parse packet: {error}"))?;
    let packet = &envelope["packets"][0];
    assert_eq!(packet["verify_command"], raw, "{packet}");
    assert_eq!(packet["verify_cwd"], "py", "{packet}");
    assert_eq!(packet["repair_card"]["verify_cwd"], "py", "{packet}");
    assert_eq!(packet["llm_guidance"]["verify_command"], rooted, "{packet}");
    let prompt = packet["llm_guidance"]["prompt"]
        .as_str()
        .unwrap_or_default();
    assert!(prompt.contains(rooted), "{prompt}");
    let copyable = packet["llm_guidance"]["copyable_packet"].to_string();
    assert!(copyable.contains("cd -- py"), "{copyable}");

    let queue = render_agent_gap_record_queue_json(
        ".",
        "gap-ledger.json",
        std::slice::from_ref(&record),
        record.language.as_str(),
        10,
    )?;
    assert!(
        queue.contains(&serde_json::to_string(rooted).unwrap_or_default()),
        "{queue}"
    );

    let root_level = GapRecord {
        verification_commands: vec![raw.to_string()],
        command_specs: None,
        ..typed_gap_record()?
    };
    let packet = render_agent_gap_record_packet_json("gap-ledger.json", &root_level)?;
    assert!(!packet.contains("verify_cwd"), "{packet}");
    assert!(!packet.contains("cd -- py"), "{packet}");
    Ok(())
}

#[test]
fn gap_record_packet_and_queue_reject_blank_or_mixed_legacy_commands() -> Result<(), String> {
    let valid = typed_gap_record()?;
    for invalid_commands in [
        vec![" \t ".to_string()],
        vec!["cargo test -p ripr".to_string(), "  ".to_string()],
    ] {
        let record = GapRecord {
            verification_commands: invalid_commands,
            ..valid.clone()
        };
        let error = render_agent_gap_record_packet_json("gap-ledger.json", &record)
            .err()
            .ok_or_else(|| "blank verification route produced an agent packet".to_string())?;
        if error != "requires nonblank verification_commands" {
            return Err(format!("unexpected blank-route rejection: {error}"));
        }
        let queue = render_agent_gap_record_queue_json(
            ".",
            "gap-ledger.json",
            std::slice::from_ref(&record),
            "rust",
            10,
        )?;
        let queue: Value = serde_json::from_str(&queue)
            .map_err(|error| format!("parse blank-route queue: {error}"))?;
        if queue
            .get("packets")
            .and_then(Value::as_array)
            .is_none_or(|packets| !packets.is_empty())
        {
            return Err(format!("blank verification route entered queue: {queue}"));
        }
    }

    let blank_receipt = GapRecord {
        receipt_command: Some(" \t ".to_string()),
        ..valid
    };
    if render_agent_gap_record_packet_json("gap-ledger.json", &blank_receipt)
        != Err("requires nonblank receipt_command".to_string())
    {
        return Err("blank receipt route produced an agent packet".to_string());
    }
    Ok(())
}

#[test]
fn gap_record_packet_rejects_ineligible_no_action_records() -> Result<(), String> {
    let records = crate::output::gap_decision_ledger::parse_gap_records_json(
        r#"{"records":[{
              "gap_id": "gap:already-observed",
              "source_currentness": "candidate_current",
              "kind":"NoActionAlreadyObserved",
              "language":"rust",
              "language_status":"stable",
              "scope":"pr_local",
              "policy_state":"resolved",
              "repairability":"no_action",
              "repair_route":{"route_kind":"NoAction"},
              "verification_commands":["cargo xtask fixtures"],
              "projection_eligibility":{"agent_packet":{"eligible":false,"reason":"already_observed"}}
            }]}"#,
    )?;
    let record = records
        .first()
        .ok_or_else(|| "expected parsed gap record".to_string())?;
    assert_eq!(
        render_agent_gap_record_packet_json("gap-ledger.json", record),
        Err(
            "is not agent-packet eligible: a test already observes this gap, so there is no repair to drive"
                .to_string()
        )
    );
    Ok(())
}

#[test]
fn packet_v2_normalizes_windows_related_test_paths() -> Result<(), String> {
    let mut entry = weakly_gripped_classified();
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).file =
        PathBuf::from(r"tests\pricing.rs");

    let json = render_agent_seam_packets_json(&[entry], None);
    // A backslash is a separator on Windows and a file-name byte, spelled
    // `%5C`, on Unix (#15908).
    let expected = if cfg!(unix) {
        "\"file\": \"tests%5Cpricing.rs\""
    } else {
        "\"file\": \"tests/pricing.rs\""
    };
    assert!(
        json.contains(expected),
        "expected normalized related test file in packet JSON, got {json}"
    );
    assert!(
        !json.contains(r"tests\\pricing.rs"),
        "expected packet JSON to avoid host-specific separators, got {json}"
    );
    Ok(())
}

#[test]
fn packet_v2_carries_patterns_to_imitate_and_avoid() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    for needle in [
        "\"patterns_to_imitate\": [",
        "\"reason\": \"strong exact_value oracle with high relation\"",
        "\"patterns_to_avoid\": [",
        "\"pattern\": \"adding another test with only already-observed values\"",
        "\"reason\": \"candidate values should include the missing discriminator\"",
    ] {
        if !json.contains(needle) {
            return Err(format!("missing pattern field {needle:?} in: {json}"));
        }
    }
    Ok(())
}

#[test]
fn targeted_test_brief_carries_plain_text_work_order() -> Result<(), String> {
    let brief = targeted_test_brief_for_classified_seam(&weakly_gripped_classified());
    for needle in [
        "Target seam:",
        "- src/pricing.rs:88",
        "- predicate_boundary",
        "- weak, weakly_gripped",
        "- owner: pricing::discounted_total",
        "Why it matters:",
        "- Related test evidence: below_threshold_has_no_discount uses strong exact value oracle.",
        "- Missing discriminator: discount_threshold (equality boundary) (observed values do not include the equality-boundary case)",
        "Add a targeted test:",
        "- Suggested file: tests/pricing.rs",
        "- Suggested name: discounted_total_boundary_test",
        "- Candidate value: discount_threshold (equality boundary)",
        "- Assertion guidance: assert_eq!(discounted_total(/* boundary input where amount >= discount_threshold */), /* expected */)",
        "Imitate:",
        "- below_threshold_has_no_discount (strong exact_value oracle with high relation)",
        "Avoid:",
        "- adding another test with only already-observed values",
    ] {
        if !brief.contains(needle) {
            return Err(format!("missing brief text {needle:?} in:\n{brief}"));
        }
    }
    Ok(())
}

#[test]
fn targeted_test_brief_fails_closed_when_no_related_test_exists() -> Result<(), String> {
    let brief = targeted_test_brief_for_classified_seam(&ungripped_classified());
    for needle in [
        "- No related test location is visible in saved-workspace analysis.",
        "- Suggested file: not_applicable",
        "- Assertion guidance: not_applicable",
        "- Target-placement route: producer-owned route readiness is not eligible for a repair target",
        "- copying a smoke-only test shape",
    ] {
        if !brief.contains(needle) {
            return Err(format!(
                "missing inferred brief text {needle:?} in:\n{brief}"
            ));
        }
    }
    Ok(())
}

#[test]
fn targeted_test_brief_oracle_wording_distinguishes_ungraded_assertions() -> Result<(), String> {
    for (kind, strength, expected) in [
        (
            OracleKind::ExactValue,
            OracleStrength::Unknown,
            "exact value oracle, not graded against this probe",
        ),
        (
            OracleKind::Unknown,
            OracleStrength::Unknown,
            "an unclassified oracle, not graded against this probe",
        ),
        (
            OracleKind::ExactValue,
            OracleStrength::Strong,
            "strong exact value oracle",
        ),
    ] {
        let mut entry = weakly_gripped_classified();
        entry.evidence.related_tests = vec![std::sync::Arc::new(related_test_with(
            "observes_price",
            kind,
            strength,
            crate::analysis::test_grip_evidence::RelationConfidence::High,
        ))];
        let brief = targeted_test_brief_for_classified_seam(&entry);
        let row = brief
            .lines()
            .find(|line| line.starts_with("- Related test evidence:"))
            .ok_or_else(|| format!("missing related-test evidence: {brief}"))?;
        assert_eq!(
            row,
            format!("- Related test evidence: observes_price uses {expected}.")
        );
    }
    Ok(())
}

#[test]
fn packet_v2_fails_closed_when_no_related_test_exists() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[ungripped_classified()], None);
    for needle in [
        "\"recommended_test\": {\"name\": \"not_applicable\"",
        "\"file\": \"not_applicable\"",
        "\"nearest_strong_test_to_imitate\": null",
        "\"confidence\": \"low\"",
    ] {
        if !json.contains(needle) {
            return Err(format!(
                "missing inferred recommendation {needle:?} in: {json}"
            ));
        }
    }
    Ok(())
}

#[test]
fn recommended_test_target_provenance_distinguishes_test_identity_from_path() {
    let mut entry = weakly_gripped_classified();

    let integration = recommended_test_for(&entry);
    assert_eq!(
        integration.target_kind,
        RecommendedTestTargetKind::ExistingTest
    );
    assert!(integration.symbol_id.is_some());

    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).file =
        PathBuf::from("src/pricing.rs");
    let inline = recommended_test_for(&entry);
    assert_eq!(inline.target_kind, RecommendedTestTargetKind::ExistingTest);
    assert!(inline.symbol_id.is_some());

    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target = None;
    let production_fallback = recommended_test_for(&entry);
    assert_eq!(
        production_fallback.target_kind,
        RecommendedTestTargetKind::Unresolved
    );
    assert!(production_fallback.symbol_id.is_none());
    assert_eq!(
        production_fallback.source,
        RecommendedTestSource::Unresolved
    );

    entry.evidence.related_tests.clear();
    let inferred = recommended_test_for(&entry);
    assert_eq!(inferred.target_kind, RecommendedTestTargetKind::Unresolved);
    assert_eq!(inferred.file, "not_applicable");

    let explicit_inline = RecommendedTest {
        name: "discounted_total_inline_boundary".to_string(),
        file: "src/pricing.rs".to_string(),
        target_kind: RecommendedTestTargetKind::NewInlineTestModule,
        symbol_id: None,
        source: RecommendedTestSource::RelatedTestEvidence,
        reason: "producer explicitly selected an inline test module".to_string(),
    };
    assert_eq!(
        explicit_inline.target_kind,
        RecommendedTestTargetKind::NewInlineTestModule
    );

    let binding = RepoSeam::new(
        "src/jsc/Blob.rs",
        "Blob::from_js_without_defer_gc",
        SeamKind::PredicateBoundary,
        42,
        88,
        "array_buffer.shared || array_buffer.resizable",
        RequiredDiscriminator::BoundaryValue {
            description: "array_buffer.shared || array_buffer.resizable".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let unresolved = recommended_test_for(&classified_with(
        binding,
        SeamGripClass::Ungripped,
        Vec::new(),
    ));
    assert_eq!(
        unresolved.target_kind,
        RecommendedTestTargetKind::Unresolved
    );
    assert_eq!(unresolved.file, "not_applicable");
}

#[test]
fn recommended_test_name_avoids_existing_test_in_target_file() {
    let mut entry = weakly_gripped_classified();
    let expected_base = recommended_test_for(&entry).name;
    entry
        .evidence
        .related_tests
        .push(std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: expected_base.clone(),
            file: PathBuf::from("tests/pricing.rs"),
            line: 40,
            test_target: None,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "existing targeted test".to_string(),
            relation_reason: crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        }));
    let recommended = recommended_test_for(&entry);
    assert_eq!(
        recommended.name,
        format!("{expected_base}_2"),
        "pilot must not suggest a test name that already exists in the file"
    );

    entry
        .evidence
        .related_tests
        .push(std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: format!("{expected_base}_2"),
            file: PathBuf::from("tests/pricing.rs"),
            line: 41,
            test_target: None,
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "second collision".to_string(),
            relation_reason: crate::analysis::test_grip_evidence::RelationReason::DirectOwnerCall,
            relation_confidence: crate::analysis::test_grip_evidence::RelationConfidence::High,
        }));
    let recommended = recommended_test_for(&entry);
    assert_eq!(
        recommended.name,
        format!("{expected_base}_3"),
        "must skip every taken spelling in the target file"
    );
}

#[test]
fn recommended_test_name_suffixes_when_unrelated_function_occupies_base() {
    let mut entry = weakly_gripped_classified();
    let base = recommended_test_for(&entry).name;
    entry.evidence.repair_target_spelled_function_names.insert(
        PathBuf::from("tests/pricing.rs"),
        BTreeSet::from([base.clone()]),
    );
    assert_eq!(
        recommended_test_for(&entry).name,
        format!("{base}_2"),
        "unrelated existing function names must reserve the base spelling"
    );
}

#[test]
fn recommended_test_name_keeps_base_when_target_file_has_no_collision() {
    let mut entry = weakly_gripped_classified();
    let base = recommended_test_for(&entry).name;
    entry.evidence.repair_target_spelled_function_names.insert(
        PathBuf::from("tests/pricing.rs"),
        BTreeSet::from(["unrelated_helper".to_string()]),
    );
    assert_eq!(
        recommended_test_for(&entry).name,
        base,
        "a free base name must stay unchanged"
    );
}

#[test]
fn recommended_test_name_skips_second_and_third_suffixes_from_target_file_names() {
    let mut entry = weakly_gripped_classified();
    let base = recommended_test_for(&entry).name;
    entry.evidence.repair_target_spelled_function_names.insert(
        PathBuf::from("tests/pricing.rs"),
        BTreeSet::from([
            base.clone(),
            format!("{base}_2"),
            "another_helper".to_string(),
        ]),
    );
    assert_eq!(
        recommended_test_for(&entry).name,
        format!("{base}_3"),
        "must walk _2, _3 while unrelated names do not occupy the suffixes"
    );
}

/// #19135: suffixing must use producer-built `repair_target_spelled_function_names`,
/// not hand-populated packet fixtures alone.
#[test]
fn recommended_test_name_suffixes_from_producer_indexed_target_file_names() -> Result<(), String> {
    use crate::analysis::repair_route::is_safe_for_repair_packet;
    use crate::analysis::test_grip_evidence::evidence_for_seam;
    use crate::analysis::{ClassifiedSeam, classify_seam, inventory_seams_from_index};

    let prod = PathBuf::from("src/pricing.rs");
    let prod_src = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
    let tests = PathBuf::from("tests/pricing.rs");
    let tests_src = r#"
fn discounted_total_boundary_test() {}

#[test]
fn below_threshold_has_no_discount() {
    assert_eq!(discounted_total(50, 100), 50);
}

#[test]
fn far_above_threshold_discounts() {
    assert_eq!(discounted_total(10_000, 100), 9_990);
}
"#;
    let workspace = crate::analysis::test_grip_evidence::tests::workspace_index_from_files(&[
        (prod.clone(), prod_src),
        (tests.clone(), tests_src),
    ])?;
    let index = &*workspace;
    let seam = inventory_seams_from_index(std::slice::from_ref(&prod), index)
        .into_iter()
        .find(|candidate| candidate.kind() == SeamKind::PredicateBoundary)
        .ok_or_else(|| "expected predicate boundary seam".to_string())?;
    let evidence = evidence_for_seam(&seam, index);
    assert!(
        evidence
            .repair_target_spelled_function_names
            .get(&tests)
            .is_some_and(|names| names.contains("discounted_total_boundary_test")),
        "producer must carry unrelated helper spelling"
    );
    let class = classify_seam(&seam, &evidence);
    let entry = ClassifiedSeam {
        seam,
        evidence,
        class,
    };
    if !is_safe_for_repair_packet(&entry) {
        return Err("expected weak boundary fixture to be repair-packet ready".to_string());
    }
    let base = "discounted_total_boundary_test";
    assert_eq!(
        recommended_test_for(&entry).name,
        format!("{base}_2"),
        "packet must suffix using producer-owned target-file names"
    );
    let mut stripped = entry;
    stripped
        .evidence
        .repair_target_spelled_function_names
        .clear();
    assert_eq!(
        recommended_test_for(&stripped).name,
        base,
        "without producer map uniquify regresses to related-test-only names"
    );
    Ok(())
}

#[test]
fn producer_owned_inline_unit_proposal_projects_as_new_inline_module() {
    use crate::analysis::repair_route::{
        NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission, NewTestTargetProposal,
    };
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount >= discount_threshold".to_string(),
        reason: "no observed activation values for boundary predicate".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(NewTestTargetProposal {
            kind: NewTestKind::InlineUnit,
            file: PathBuf::from("src/pricing.rs"),
            owner: "pricing::discounted_total".to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        region: None,
        blocker: None,
        owner_inline_region: None,
    });
    let recommended = recommended_test_for(&entry);
    assert_eq!(
        recommended.target_kind,
        RecommendedTestTargetKind::NewInlineTestModule
    );
    assert_eq!(recommended.file.replace('\\', "/"), "src/pricing.rs");
    assert!(recommended.symbol_id.is_none());
}

#[test]
fn packet_queue_excludes_cross_language_binding_seam_without_rust_test_context()
-> Result<(), String> {
    let seam = RepoSeam::new(
        "src/jsc/Blob.rs",
        "Blob::from_js_without_defer_gc",
        SeamKind::PredicateBoundary,
        42,
        88,
        "array_buffer.shared || array_buffer.resizable",
        RequiredDiscriminator::BoundaryValue {
            description: "array_buffer.shared || array_buffer.resizable".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let json = render_agent_seam_packets_json(
        &[classified_with(seam, SeamGripClass::Ungripped, Vec::new())],
        None,
    );

    for needle in ["\"packets_total\": 0", "\"packets\": []"] {
        if !json.contains(needle) {
            return Err(format!("missing packet exclusion {needle:?} in: {json}"));
        }
    }
    for forbidden in ["\"task\":", "tests/blob_tests.rs", "recommended_test"] {
        if json.contains(forbidden) {
            return Err(format!(
                "cross-language binding seam should not emit {forbidden:?}: {json}"
            ));
        }
    }
    Ok(())
}

#[test]
fn targeted_test_brief_fails_closed_for_cross_language_target_unresolved() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/jsc/Blob.rs",
        "Blob::from_js_without_defer_gc",
        SeamKind::PredicateBoundary,
        42,
        88,
        "array_buffer.shared || array_buffer.resizable",
        RequiredDiscriminator::BoundaryValue {
            description: "array_buffer.shared || array_buffer.resizable".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let brief = targeted_test_brief_for_classified_seam(&classified_with(
        seam,
        SeamGripClass::Ungripped,
        Vec::new(),
    ));

    for needle in [
        "- Suggested file: not_applicable",
        "- Suggested name: not_applicable",
        "analysis/cross-language-test-target-inference",
    ] {
        if !brief.contains(needle) {
            return Err(format!(
                "missing target-unresolved brief text {needle:?} in:\n{brief}"
            ));
        }
    }
    for forbidden in ["tests/blob_tests.rs", "tests/Blob_tests.rs"] {
        if brief.contains(forbidden) {
            return Err(format!(
                "cross-language binding seam should not infer {forbidden:?}:\n{brief}"
            ));
        }
    }
    Ok(())
}

#[test]
fn targeted_test_brief_surfaces_external_observer_as_navigation_only() -> Result<(), String> {
    let external_target = external_observer_test();
    assert!(explicit_external_observer_target(&external_target));
    let mut unconfigured_external_target = external_target.clone();
    unconfigured_external_target.evidence_summary = "TypeScript exact value observer".to_string();
    assert!(!explicit_external_observer_target(
        &unconfigured_external_target
    ));
    let entry = external_entry(external_target);
    let brief = targeted_test_brief_for_classified_seam(&entry);

    for needle in [
        "Target placement blocked:",
        "- Suggested file: not_applicable",
        "External observer target (navigation only):",
        "- Target: test/js/web/fetch/blob.test.ts:41",
        "- Test: blob copies resizable buffers",
        "- Language: typescript",
        "- Authority: navigation_only_external_observer_context; no automated repair route — ripr cannot drive an edit from this external-language observer, so open the test above and work by hand",
    ] {
        if !brief.contains(needle) {
            return Err(format!(
                "missing navigation-only target text {needle:?} in:\n{brief}"
            ));
        }
    }
    for forbidden in ["tests/blob_tests.rs", "ripr agent verify"] {
        if brief.contains(forbidden) {
            return Err(format!(
                "navigation-only target should not become repair guidance {forbidden:?}:\n{brief}"
            ));
        }
    }
    Ok(())
}

#[test]
fn packet_queue_excludes_binding_seam_with_unrelated_rust_test_context() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/jsc/Blob.rs",
        "Blob::from_js_without_defer_gc",
        SeamKind::PredicateBoundary,
        42,
        88,
        "array_buffer.shared || array_buffer.resizable",
        RequiredDiscriminator::BoundaryValue {
            description: "array_buffer.shared || array_buffer.resizable".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let mut unrelated_rust_test = related_test_with(
        "blob_module_smoke",
        OracleKind::BroadError,
        OracleStrength::Smoke,
        crate::analysis::test_grip_evidence::RelationConfidence::Medium,
    );
    unrelated_rust_test.file = PathBuf::from("tests/blob_smoke.rs");
    unrelated_rust_test.relation_reason = RelationReason::SameModule;
    let entry = classified_with(
        seam,
        SeamGripClass::WeaklyGripped,
        vec![unrelated_rust_test],
    );

    let json = render_agent_seam_packets_json(std::slice::from_ref(&entry), None);
    for needle in ["\"packets_total\": 0", "\"packets\": []"] {
        if !json.contains(needle) {
            return Err(format!("missing packet exclusion {needle:?} in: {json}"));
        }
    }
    let brief = targeted_test_brief_for_classified_seam(&entry);
    for forbidden in ["tests/blob_smoke.rs", "tests/blob_tests.rs"] {
        if brief.contains(forbidden) || json.contains(forbidden) {
            return Err(format!(
                "binding seam should not suggest unrelated Rust target {forbidden:?}; brief:\n{brief}\njson:\n{json}"
            ));
        }
    }
    if !brief.contains("- Suggested file: not_applicable") {
        return Err(format!("missing fail-closed target in:\n{brief}"));
    }
    Ok(())
}

#[test]
fn inferred_test_file_prefers_existing_source_module_tests() {
    assert_eq!(
        inferred_test_file(
            std::path::Path::new("crates/ripr/src/lsp.rs"),
            "serve_stdio"
        ),
        "crates/ripr/src/lsp/tests.rs"
    );
}

#[test]
fn inferred_test_file_keeps_legacy_path_when_module_tests_are_missing() {
    assert_eq!(
        inferred_test_file(
            std::path::Path::new("crates/ripr/src/not_a_real_module/render_helpers.rs"),
            "push_markdown_recommendation"
        ),
        "tests/render_helpers_tests.rs"
    );
}

#[test]
fn inferred_test_file_prefers_existing_ancestor_module_tests() {
    assert_eq!(
        inferred_test_file(
            std::path::Path::new("crates/ripr/src/output/pilot/render/render_helpers.rs"),
            "push_markdown_recommendation"
        ),
        "crates/ripr/src/output/pilot/tests.rs"
    );
}

#[test]
fn packet_v2_recommends_existing_source_module_test_file_when_visible() -> Result<(), String> {
    let seam = RepoSeam::new(
        "crates/ripr/src/lsp.rs",
        "lsp::serve_stdio",
        SeamKind::CallPresence,
        42,
        42,
        "tokio::io::stdin()",
        RequiredDiscriminator::CallSite {
            target: "tokio::io::stdin()".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let json = render_agent_seam_packets_json(
        &[classified_with(seam, SeamGripClass::Ungripped, Vec::new())],
        None,
    );

    assert!(
        json.contains("\"file\": \"not_applicable\""),
        "expected unresolved target in: {json}"
    );
    assert!(json.contains("\"task\": \"inspect_static_limitation\""));
    Ok(())
}

#[test]
fn packet_v2_recommends_existing_ancestor_module_test_file_when_visible() -> Result<(), String> {
    let seam = RepoSeam::new(
        "crates/ripr/src/output/pilot/render/render_helpers.rs",
        "push_markdown_recommendation",
        SeamKind::CallPresence,
        64,
        64,
        "targeted_test_brief_outline_for_classified_seam(entry)",
        RequiredDiscriminator::CallSite {
            target: "targeted_test_brief_outline_for_classified_seam(entry)".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let json = render_agent_seam_packets_json(
        &[classified_with(seam, SeamGripClass::Ungripped, Vec::new())],
        None,
    );

    assert!(
        json.contains("\"file\": \"not_applicable\""),
        "expected unresolved target in: {json}"
    );
    assert!(json.contains("\"task\": \"inspect_static_limitation\""));
    Ok(())
}

#[test]
fn packet_v2_carries_exact_error_variant_guidance_for_error_seams() -> Result<(), String> {
    let seam = seam_with(
        "auth::authenticate",
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "AuthError::RevokedToken".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    let related = related_test_with(
        "empty_token_is_rejected",
        OracleKind::BroadError,
        OracleStrength::Weak,
        crate::analysis::test_grip_evidence::RelationConfidence::High,
    );
    let mut entry = classified_with(seam, SeamGripClass::WeaklyGripped, vec![related]);
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "AuthError::RevokedToken".to_string(),
        reason: "producer identified the exact error variant as missing".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let json = render_agent_seam_packets_json(&[entry], None);
    for needle in [
        "\"name\": \"authenticate_exact_error_variant\"",
        "\"candidate_values\": [",
        "\"value\": \"AuthError::RevokedToken\"",
        "\"missing_oracle_shape\": \"exact error-variant assertion",
        "\"basis\":\"seam_required_discriminator\"",
        "\"state\":\"concrete\"",
        "let err = authenticate(/* trigger AuthError::RevokedToken */).expect_err",
        "assert!(matches!(err, AuthError::RevokedToken",
        "\"pattern\": \"broad_error in empty_token_is_rejected\"",
        "\"pattern\": \"treating any Err(_) / is_err() / expect_err() as sufficient\"",
    ] {
        if !json.contains(needle) {
            return Err(format!(
                "missing error-variant guidance {needle:?} in: {json}"
            ));
        }
    }
    Ok(())
}

#[test]
fn error_variant_pattern_spells_tuple_unit_and_struct_shapes() {
    // Tuple: the bare path alone is not a valid pattern (#17116).
    assert_eq!(
        error_variant_pattern_for(
            "CartError::TooManyItems",
            "return Err(CartError::TooManyItems(self.items.len()))"
        ),
        Some("CartError::TooManyItems(..)".to_string())
    );
    // Unit: the bare path is the complete pattern.
    assert_eq!(
        error_variant_pattern_for("CartError::Empty", "return Err(CartError::Empty)"),
        Some("CartError::Empty".to_string())
    );
    // Struct: the pattern needs the field wildcard.
    assert_eq!(
        error_variant_pattern_for(
            "CartError::BadLine",
            "return Err(CartError::BadLine { line: 3 })"
        ),
        Some("CartError::BadLine { .. }".to_string())
    );
    // Ambiguous occurrences disagree about the shape, so the concrete
    // pattern is withheld rather than guessed from the first hit.
    assert_eq!(
        error_variant_pattern_for(
            "CartError::BadLine",
            "if retry { return Err(CartError::BadLine { line: 1 }); } Err(CartError::BadLine(2))"
        ),
        None
    );
    // No direct `Err(...)` construction: the shape is unknown, so the
    // pattern uses `{ .. }`, valid for unit, tuple and struct variants.
    assert_eq!(
        error_variant_pattern_for(
            "CartError::Empty",
            "match e { CartError::Empty => 0, _ => handle(CartError::Empty(1)) }"
        ),
        Some("CartError::Empty { .. }".to_string())
    );
    assert_eq!(
        error_variant_pattern_for(
            "CartError::Wrapped",
            "parse(raw).map_err(CartError::Wrapped)"
        ),
        Some("CartError::Wrapped { .. }".to_string())
    );
    // A same-named string payload or another enum's same-named variant is
    // not a second construction shape (review finding on #17181).
    assert_eq!(
        error_variant_pattern_for(
            "ParseError::BadLine",
            r#"return Err(ParseError::BadLine("BadLine"))"#
        ),
        Some("ParseError::BadLine(..)".to_string())
    );
    assert_eq!(
        error_variant_pattern_for(
            "ParseError::BadLine",
            "return Err(ParseError::BadLine(OtherError::BadLine))"
        ),
        Some("ParseError::BadLine(..)".to_string())
    );
    // A seam expression that is the constructor itself is direct.
    assert_eq!(
        error_variant_pattern_for("AuthError::RevokedToken", "AuthError::RevokedToken"),
        Some("AuthError::RevokedToken".to_string())
    );
    assert_eq!(
        error_variant_pattern_for("CartError::TooManyItems", "CartError::TooManyItems(3)"),
        Some("CartError::TooManyItems(..)".to_string())
    );
    // `Self::` spells the same owner.
    assert_eq!(
        error_variant_pattern_for("CartError::Empty", "return Err(Self::Empty)"),
        Some("CartError::Empty".to_string())
    );
    // A converted construction is not the value `expect_err` returns.
    assert_eq!(
        error_variant_pattern_for(
            "CartError::Wrapped",
            "return Err(CartError::Wrapped(e).into())"
        ),
        None
    );
    assert_eq!(
        error_variant_pattern_for("CartError::Empty", "Err(CartError::Empty.into())"),
        None
    );
    // Repeated constructions of one shape still establish it.
    assert_eq!(
        error_variant_pattern_for(
            "CartError::TooManyItems",
            "Err(CartError::TooManyItems(1)).or(Err(CartError::TooManyItems(2)))"
        ),
        Some("CartError::TooManyItems(..)".to_string())
    );
    // An identity that spells its own payload carries the shape itself.
    assert_eq!(
        error_variant_payload_pattern("CartError::TooManyItems(self.items.len())"),
        Some("CartError::TooManyItems(..)".to_string())
    );
    assert_eq!(
        error_variant_payload_pattern("CartError::BadLine { line }"),
        Some("CartError::BadLine { .. }".to_string())
    );
    // A constructor followed by a conversion does not occupy the whole
    // payload, so no pattern for the unconverted value is offered.
    assert_eq!(
        error_variant_payload_pattern("Err(ParseError { line }.into())"),
        None
    );
    assert_eq!(
        error_variant_payload_pattern("Err(ParseError { line })"),
        Some("ParseError { .. }".to_string())
    );
}

#[test]
fn error_variant_assertion_shape_fallback_names_exact_variant_without_nested_comments() {
    let seam = seam_with(
        "auth::authenticate",
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "AuthError::RevokedToken".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    let classified = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());
    let shape = assertion_shape_for_entry(&classified);

    assert_eq!(
        shape.kind().map(AssertionKind::as_str),
        Some("exact_error_variant")
    );
    assert!(
        shape
            .example()
            .unwrap_or_default()
            .contains("authenticate(/* trigger AuthError::RevokedToken */)")
    );
    assert!(
        shape
            .example()
            .unwrap_or_default()
            .contains("expect_err(\"expected AuthError::RevokedToken\")")
    );
    assert!(
        shape
            .example()
            .unwrap_or_default()
            .contains("assert!(matches!(err, AuthError::RevokedToken")
    );
    assert!(
        !shape
            .example()
            .unwrap_or_default()
            .contains("/* trigger /*")
    );
}

#[test]
fn wellformed_string_literal_rejects_compound_expressions() {
    // First and last character are quotes, but the payload is a runtime
    // expression, not one literal: it must not be advertised as a
    // comparable literal in a generated assertion.
    assert!(!wellformed_string_literal("\"a\".to_owned() + \"b\""));
    assert!(!wellformed_string_literal("\"a\" + \"b\""));
    assert!(!wellformed_string_literal("\"\nx\""));
    // Controls: plain and escaped-quote literals stay well-formed.
    assert!(wellformed_string_literal("\"a\""));
    assert!(wellformed_string_literal("\"\""));
    assert!(wellformed_string_literal("\"a\\\"b\""));
}

#[test]
fn error_variant_assertion_shape_with_owned_string_payload_binds_and_compares_literal() {
    // #7391: `Err("...".to_string())` identities used to be spliced into
    // the example verbatim, producing unescaped nested quotes, a
    // `matches!` against the `Result` after `expect_err` had already
    // unwrapped it, and a method call in pattern position. The example
    // must now bind the payload and compare it to the literal, with the
    // `expect_err` label correctly escaped.
    let seam = seam_with(
        "net::parse_port",
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "Err(\"port must be greater than zero\".to_string())".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    let classified = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());
    let shape = assertion_shape_for_entry(&classified);
    let example = shape.example().unwrap_or("expected a concrete example");

    let escaped_label =
        "expect_err(\"expected Err(\\\"port must be greater than zero\\\".to_string())\")";
    let bound_payload = "message if message == \"port must be greater than zero\"";
    assert_eq!(shape.state(), AssertionState::Concrete);
    assert!(
        example.contains(escaped_label),
        "expect_err label must escape the payload quotes: {example}"
    );
    assert!(
        example.contains(bound_payload),
        "payload must bind by value and compare to the literal: {example}"
    );
    assert!(
        !example.contains("\"expected Err(\""),
        "unescaped nested quotes must not survive: {example}"
    );
    assert!(
        !example.contains("matches!(err, Err("),
        "the payload bound by expect_err is not a Result; no Err(..) pattern: {example}"
    );
}

#[test]
fn error_variant_assertion_shape_with_format_payload_stays_non_concrete() {
    // #7391: `format!(...)` payloads cannot appear in pattern position,
    // so no compilable example exists. The shape must downgrade to a
    // named static limitation instead of serializing a broken example
    // as "concrete".
    let seam = seam_with(
        "net::parse_port",
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "Err(format!(\"invalid port value: {raw}\"))".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    let classified = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());
    let shape = assertion_shape_for_entry(&classified);

    assert_eq!(shape.state(), AssertionState::Unresolved);
    assert!(shape.example().is_none());
    assert_eq!(
        shape.guidance().reason(),
        Some(GuidanceReason::StaticLimitationBlocksDerivation)
    );
    let json = assertion_guidance_json(&shape);
    assert_eq!(json["state"], "unresolved");
    assert_eq!(json["example"], serde_json::Value::Null);
    assert_eq!(json["reason"], "static_limitation_blocks_derivation");
}

#[test]
fn error_variant_suggested_assertion_template_is_compile_clean_for_plain_paths() {
    // Control: the historical plain-path variant keeps its exact
    // template so the #7391 tightening does not regress nameable
    // variants.
    let seam = seam_with(
        "auth::authenticate",
        SeamKind::ErrorVariant,
        RequiredDiscriminator::ErrorVariant {
            variant: "AuthError::RevokedToken".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    let classified = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());
    let shape = assertion_shape_for_entry(&classified);
    let example = shape.example().unwrap_or("expected a concrete example");

    assert_eq!(shape.state(), AssertionState::Concrete);
    assert!(
        example.contains("assert!(matches!(err, AuthError::RevokedToken"),
        "plain path pattern must be preserved: {example}"
    );
    assert!(
        example.contains("expect_err(\"expected AuthError::RevokedToken\")"),
        "plain path label needs no escaping: {example}"
    );
}

#[test]
fn generic_assertion_templates_without_consumed_discriminator_stay_unresolved() {
    let cases = [
        (
            SeamKind::ReturnValue,
            RequiredDiscriminator::ReturnValue {
                description: "returned score".to_string(),
            },
            ExpectedSink::ReturnValue,
        ),
        (
            SeamKind::FieldConstruction,
            RequiredDiscriminator::FieldValue {
                field: "quote.total".to_string(),
            },
            ExpectedSink::OutputField,
        ),
        (
            SeamKind::MatchArm,
            RequiredDiscriminator::MatchArmTaken {
                arm: "Some(value)".to_string(),
            },
            ExpectedSink::ReturnValue,
        ),
    ];

    for (kind, required, sink) in cases {
        let entry = classified_with(
            seam_with("pricing::calculate", kind, required, sink),
            SeamGripClass::WeaklyGripped,
            Vec::new(),
        );
        let shape = assertion_shape_for_entry(&entry);
        assert_eq!(shape.state(), AssertionState::Unresolved);
        assert!(shape.example().is_none());
        assert_eq!(
            shape.guidance().reason(),
            Some(GuidanceReason::ProducerFactAbsent)
        );
    }
}

/// A match-arm seam whose repair the producer started gets a template that
/// names the arm the drafted call must select; a guard or wildcard arm names
/// no input, an arm no related test runs (its route withholds) keeps the
/// template unresolved, and without the producer fact the template stays
/// unresolved too (above).
#[test]
fn match_arm_template_names_the_arm_its_input_must_select() {
    let entry_with_reason = |arm: &str, reason: &str| {
        let mut entry = classified_with(
            seam_with(
                "pricing::price_cents",
                SeamKind::MatchArm,
                RequiredDiscriminator::MatchArmTaken {
                    arm: arm.to_string(),
                },
                ExpectedSink::ReturnValue,
            ),
            SeamGripClass::WeaklyGripped,
            Vec::new(),
        );
        entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
            value: arm.to_string(),
            reason: reason.to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        entry
    };
    let entry_for = |arm: &str| entry_with_reason(arm, MATCH_ARM_START_REASON);
    for (arm, pattern) in [
        ("Size::Medium =>", "Size::Medium"),
        ("2 =>", "2"),
        ("\"silver\" =>", "\"silver\""),
        ("\"a=>b\" =>", "\"a=>b\""),
    ] {
        let shape = assertion_shape_for_entry(&entry_for(arm));
        assert_eq!(shape.state(), AssertionState::Concrete, "{arm}");
        assert_eq!(
            shape.example(),
            Some(
                format!(
                    "assert_eq!(price_cents(/* an input that selects the `{pattern}` arm */), /* expected */)"
                )
                .as_str()
            ),
            "{arm}"
        );
    }
    for arm in [
        "_ =>",
        "n if n > 3 =>",
        "x /* */ =>",
        "=>",
        "\"silver\" => 5,",
    ] {
        let shape = assertion_shape_for_entry(&entry_for(arm));
        assert_eq!(shape.state(), AssertionState::Unresolved, "{arm}");
        assert!(shape.example().is_none(), "{arm}");
    }
    // An arm no related test runs names its pattern as missing, but no
    // repair starts there, so the packet offers no concrete template.
    let unselected = entry_with_reason(
        "Size::Medium =>",
        "No related test call selects arm `Size::Medium =>`; observed `size` values: `Size::Small`",
    );
    assert_eq!(
        assertion_shape_for_entry(&unselected).state(),
        AssertionState::Unresolved
    );
}

#[test]
fn packet_v2_carries_side_effect_and_call_observer_guidance() -> Result<(), String> {
    let side_effect = seam_with(
        "billing::charge_customer",
        SeamKind::SideEffect,
        RequiredDiscriminator::Effect {
            sink: "payment event".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let call_presence = seam_with(
        "billing::sync_invoice",
        SeamKind::CallPresence,
        RequiredDiscriminator::CallSite {
            target: "repository.save".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let json = render_agent_seam_packets_json(
        &[
            classified_with(side_effect, SeamGripClass::Ungripped, Vec::new()),
            classified_with(call_presence, SeamGripClass::Ungripped, Vec::new()),
        ],
        None,
    );
    for needle in [
        "\"name\": \"not_applicable\"",
        "\"assertion_shape\": null",
        "\"task\": \"inspect_static_limitation\"",
    ] {
        if !json.contains(needle) {
            return Err(format!(
                "missing effect/call limitation {needle:?} in: {json}"
            ));
        }
    }
    assert!(!json.contains("assert_eq!(actual, expected)"));
    Ok(())
}

#[test]
fn packet_v2_reports_medium_and_unknown_confidence_cases() -> Result<(), String> {
    let medium_related = related_test_with(
        "helper_test_observes_output",
        OracleKind::RelationalCheck,
        OracleStrength::Medium,
        crate::analysis::test_grip_evidence::RelationConfidence::Medium,
    );
    let mut opaque = weakly_gripped_classified();
    opaque.class = SeamGripClass::Opaque;
    let json = render_agent_seam_packets_json(
        &[
            classified_with(
                seam_with(
                    "math::score",
                    SeamKind::ReturnValue,
                    RequiredDiscriminator::ReturnValue {
                        description: "score".to_string(),
                    },
                    ExpectedSink::ReturnValue,
                ),
                SeamGripClass::WeaklyGripped,
                vec![medium_related],
            ),
            opaque,
        ],
        None,
    );
    for needle in [
        "\"confidence\": \"medium\"",
        "\"reason\": \"medium relational_check oracle with medium relation\"",
        "\"task\": \"inspect_static_limitation\"",
        "\"confidence\": \"unknown\"",
    ] {
        if !json.contains(needle) {
            return Err(format!("missing confidence case {needle:?} in: {json}"));
        }
    }
    Ok(())
}

#[test]
fn suggested_assertion_helper_fails_closed_without_consumed_producer_fact() -> Result<(), String> {
    let field = classified_with(
        seam_with(
            "pricing::build_quote",
            SeamKind::FieldConstruction,
            RequiredDiscriminator::FieldValue {
                field: "quote.total".to_string(),
            },
            ExpectedSink::OutputField,
        ),
        SeamGripClass::WeaklyGripped,
        vec![related_test_with(
            "build_quote",
            OracleKind::ExactValue,
            OracleStrength::Weak,
            crate::analysis::test_grip_evidence::RelationConfidence::High,
        )],
    );
    let mut field = field;
    field.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "quote.total".to_string(),
        reason: "producer identified the output field value as missing".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let opaque_field = classified_with(
        seam_with(
            "pricing::build_quote",
            SeamKind::FieldConstruction,
            RequiredDiscriminator::FieldValue {
                field: "quote.total".to_string(),
            },
            ExpectedSink::OutputField,
        ),
        SeamGripClass::Opaque,
        Vec::new(),
    );
    let side_effect = classified_with(
        seam_with(
            "service::publish_event",
            SeamKind::SideEffect,
            RequiredDiscriminator::Effect {
                sink: "event bus publish".to_string(),
            },
            ExpectedSink::SideEffect,
        ),
        SeamGripClass::WeaklyGripped,
        Vec::new(),
    );

    assert!(suggested_assertion_for_classified_seam(&field).is_none());
    assert!(suggested_assertion_for_classified_seam(&opaque_field).is_none());
    assert!(suggested_assertion_for_classified_seam(&side_effect).is_none());
    let side_effect_shape = assertion_shape_for_entry(&side_effect);
    assert_eq!(
        side_effect_shape.state(),
        AssertionState::RequiresObserverSetup
    );
    assert!(side_effect_shape.example().is_none());
    let guidance = assertion_guidance_json(&side_effect_shape).to_string();
    assert!(guidance.contains("\"observer_kind\":\"side_effect_sink\""));
    assert!(guidance.contains("\"example\":null"));
    Ok(())
}

#[test]
fn schema_version_is_pinned_to_the_current_constant() {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    assert!(
        json.contains(&format!(
            "\"schema_version\": \"{AGENT_SEAM_PACKET_SCHEMA_VERSION}\""
        )),
        "expected schema_version {AGENT_SEAM_PACKET_SCHEMA_VERSION}: {json}"
    );
}

/// A second `write_targeted_test` seam with an identity of its own, so a
/// multi-packet envelope is not just the same seam twice.
fn second_actionable_classified() -> ClassifiedSeam {
    let mut entry = weakly_gripped_classified();
    let seam = RepoSeam::new(
        "src/shipping.rs",
        "shipping::free_shipping_total",
        SeamKind::PredicateBoundary,
        17,
        31,
        "weight >= free_shipping_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "weight >= free_shipping_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.seam_id = seam.id().clone();
    entry.seam = seam;
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "free_shipping_threshold (equality boundary)".to_string(),
        reason: "observed values do not include the equality-boundary case".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    entry
}

/// `count` inspection packets with identities of their own, so a bound has
/// a long static-limitation tail to cut (#11951).
fn static_limitation_tail(count: usize) -> Vec<ClassifiedSeam> {
    (0..count)
        .map(|index| {
            let mut entry = weakly_gripped_classified();
            let seam = RepoSeam::new(
                "src/limits.rs",
                format!("limits::opaque_{index}"),
                SeamKind::PredicateBoundary,
                100 + index,
                100 + index,
                format!("opaque_{index} >= threshold"),
                RequiredDiscriminator::BoundaryValue {
                    description: format!("opaque_{index} >= threshold"),
                },
                ExpectedSink::ReturnValue,
            );
            entry.evidence.seam_id = seam.id().clone();
            entry.seam = seam;
            entry.class = SeamGripClass::Opaque;
            entry
        })
        .collect()
}

fn pilot_bound(max: usize) -> Option<PacketBound> {
    Some(PacketBound {
        max,
        source: crate::analysis::SeamLimitSource::Default,
    })
}

fn render_pilot_packets(
    subjects: &[ClassifiedSeam],
    bound: Option<PacketBound>,
) -> Result<(String, serde_json::Value), String> {
    let text = render_agent_seam_packets_json_for_root(subjects, None, None, ".", &[], bound);
    let doc = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok((text, doc))
}

/// #13624 review: with an unreadable skipped path the envelope withholds
/// every `write_targeted_test` packet and loop command, discloses the path
/// and never reads `complete`; the pathless control still offers the repair.
#[test]
fn pilot_packets_withhold_repairs_beside_an_unreadable_skipped_path() -> Result<(), String> {
    use crate::analysis_outcome::{
        AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
    };
    let mut subjects = static_limitation_tail(2);
    subjects.push(weakly_gripped_classified());
    let (_, control) = render_pilot_packets(&subjects, None)?;
    assert_eq!(control["run_status"], "complete", "{control}");
    assert!(control["next"].is_object(), "control must offer commands");
    let limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "Restore read access.")?,
    )
    .with_path("src/locked")?;
    let text = render_agent_seam_packets_json_for_root_with_limitations(
        &subjects,
        None,
        None,
        ".",
        &[],
        None,
        &[limitation],
        None.into(),
    );
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    assert_eq!(doc["run_status"], "limited_seam_evidence", "{text}");
    assert_eq!(doc["limitations"][0]["path"], "src/locked", "{text}");
    assert_eq!(doc["limitations"][0]["scope"], "path", "{text}");
    assert!(doc.get("next").is_none(), "{text}");
    let packets = doc["packets"].as_array().ok_or("packets")?;
    assert_eq!(packets.len(), 2, "only inspection packets remain: {text}");
    for packet in packets {
        assert_ne!(packet["task"], TASK_WRITE_TARGETED_TEST, "{text}");
    }
    Ok(())
}

#[test]
fn pilot_packet_bound_cuts_the_static_limitation_tail_and_discloses_it() -> Result<(), String> {
    // Forty inspection packets precede the two writable ones in input
    // order, so the bound must reorder, not just truncate the front.
    let mut subjects = static_limitation_tail(40);
    subjects.push(weakly_gripped_classified());
    subjects.push(second_actionable_classified());
    let (full_text, full) = render_pilot_packets(&subjects, None)?;
    let (bounded_text, bounded) = render_pilot_packets(&subjects, pilot_bound(5))?;

    let full_packets = full["packets"].as_array().ok_or("full packets")?;
    let bounded_packets = bounded["packets"].as_array().ok_or("bounded packets")?;
    assert_eq!(full_packets.len(), 42, "{full}");
    assert_eq!(bounded_packets.len(), 5, "{bounded}");
    assert_eq!(bounded["packets_total"], 5, "{bounded}");
    assert_eq!(bounded["run_status"], "packet_bound_applied", "{bounded}");
    assert_eq!(
        bounded["limitations"],
        serde_json::json!([{
            "category": "pilot_packet_bound_applied",
            "packets_emitted": 5,
            "packets_eligible": 42,
            "limit_source": "default",
            "control": "RIPR_PILOT_PACKET_BUDGET",
            "repair_route": PILOT_PACKET_BOUND_ROUTE,
        }]),
        "{bounded}"
    );

    // Actionable packets lead; every kept packet is byte-for-byte the
    // packet the unbounded document carries for that seam.
    let tasks: Vec<_> = bounded_packets.iter().map(|p| p["task"].clone()).collect();
    assert_eq!(tasks[0], "write_targeted_test", "{tasks:?}");
    assert_eq!(tasks[1], "write_targeted_test", "{tasks:?}");
    assert_eq!(tasks[2], "inspect_static_limitation", "{tasks:?}");
    for packet in bounded_packets {
        assert!(full_packets.contains(packet), "{packet}");
    }

    // The bound is a presentation cut: the next block (repair-loop
    // commands) is the unbounded document's, unchanged.
    assert_eq!(bounded["next"], full["next"], "{bounded}");
    assert!(!full["next"].is_null(), "{full}");

    // Size bound with a discriminating negative: the cut file is a
    // fraction of the uncut one, and the uncut one is not small.
    assert!(
        bounded_text.len() * 4 < full_text.len(),
        "bounded {} vs full {}",
        bounded_text.len(),
        full_text.len()
    );
    assert!(bounded_text.len() < 60_000, "{}", bounded_text.len());
    Ok(())
}

/// #12064: more writable packets than the bound drops some of them, and
/// the limitation says how many; a cut of only the static-limitation tail
/// carries no such wording.
#[test]
fn pilot_packet_bound_counts_omitted_actionable_packets() -> Result<(), String> {
    let mut subjects = vec![weakly_gripped_classified(), second_actionable_classified()];
    subjects.extend(static_limitation_tail(3));

    // Bound of 1 keeps one of two writable packets: one is omitted.
    let (_, cut) = render_pilot_packets(&subjects, pilot_bound(1))?;
    let limitation = &cut["limitations"][0];
    assert_eq!(limitation["actionable_packets_omitted"], 1, "{cut}");
    let message = limitation["actionable_packets_message"]
        .as_str()
        .ok_or("message")?;
    assert!(message.contains("write_targeted_test"), "{message}");
    assert!(
        limitation["repair_route"]
            .as_str()
            .ok_or("route")?
            .contains("RIPR_PILOT_PACKET_BUDGET=0"),
        "{cut}"
    );

    // The count is the number dropped, not a flag: three writable
    // packets under a bound of 1 omit two.
    let mut three = vec![weakly_gripped_classified(), second_actionable_classified()];
    let mut third = second_actionable_classified();
    let seam = RepoSeam::new(
        "src/shipping.rs",
        "shipping::bulk_total",
        SeamKind::PredicateBoundary,
        40,
        41,
        "count >= bulk_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "count >= bulk_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    third.evidence.seam_id = seam.id().clone();
    third.seam = seam;
    third.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "bulk_threshold (equality boundary)".to_string(),
        reason: "observed values do not include the equality-boundary case".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    three.push(third);
    let (_, many) = render_pilot_packets(&three, pilot_bound(1))?;
    assert_eq!(
        many["limitations"][0]["actionable_packets_omitted"], 2,
        "{many}"
    );

    // Bound of 2 keeps both writable packets and cuts only the tail.
    let (_, tail_only) = render_pilot_packets(&subjects, pilot_bound(2))?;
    let limitation = &tail_only["limitations"][0];
    assert_eq!(limitation["packets_emitted"], 2, "{tail_only}");
    assert!(
        limitation.get("actionable_packets_omitted").is_none(),
        "{tail_only}"
    );
    assert!(
        limitation.get("actionable_packets_message").is_none(),
        "{tail_only}"
    );

    // Bound of 4 keeps both writable and part of the tail: still no
    // actionable-omission wording.
    let (_, partial) = render_pilot_packets(&subjects, pilot_bound(4))?;
    assert!(
        partial["limitations"][0]
            .get("actionable_packets_omitted")
            .is_none(),
        "{partial}"
    );
    Ok(())
}

#[test]
fn pilot_packet_bound_is_absent_when_everything_fits_or_unbounded() -> Result<(), String> {
    let mut subjects = static_limitation_tail(3);
    subjects.push(weakly_gripped_classified());
    let (unbounded_text, unbounded) = render_pilot_packets(&subjects, None)?;
    assert_eq!(unbounded["run_status"], "complete", "{unbounded}");
    assert!(unbounded.get("limitations").is_none(), "{unbounded}");
    // A bound at or above the eligible count is not a cut: no
    // disclosure, and the document is the unbounded one byte for byte.
    for max in [4, 5, 1000] {
        let (text, _) = render_pilot_packets(&subjects, pilot_bound(max))?;
        assert_eq!(text, unbounded_text, "max {max}");
    }
    // One below the eligible count is a cut and says so.
    let (_, cut) = render_pilot_packets(&subjects, pilot_bound(3))?;
    assert_eq!(cut["packets_total"], 3, "{cut}");
    assert_eq!(cut["limitations"][0]["packets_eligible"], 4, "{cut}");
    Ok(())
}

#[test]
fn pilot_packet_bound_keeps_other_run_status_and_limitations() -> Result<(), String> {
    let info = crate::analysis::SeamLimitInfo {
        analyzed: 2,
        total: 9,
        source: crate::analysis::SeamLimitSource::Default,
    };
    let subjects = static_limitation_tail(6);
    let text = render_agent_seam_packets_json_for_root(
        &subjects,
        Some(RepoExposureLimit::PilotBudget(&info)),
        None,
        ".",
        &[],
        pilot_bound(2),
    );
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    // The seam cap still owns run_status; the packet bound is added.
    assert_eq!(doc["run_status"], "seam_limit_applied", "{doc}");
    let categories: Vec<_> = doc["limitations"]
        .as_array()
        .ok_or("limitations")?
        .iter()
        .map(|limitation| limitation["category"].clone())
        .collect();
    assert_eq!(
        categories,
        [
            serde_json::json!("pilot_seam_budget_applied"),
            serde_json::json!("pilot_packet_bound_applied")
        ],
        "{doc}"
    );
    Ok(())
}

fn parsed_envelope(json: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(json).map_err(|err| format!("packet JSON did not parse: {err}: {json}"))
}

#[test]
fn actionable_packet_carries_a_suggested_test_command_marked_not_yet_runnable() -> Result<(), String>
{
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    let value = parsed_envelope(&json)?;
    let packet = &value["packets"][0];
    if packet["task"] != TASK_WRITE_TARGETED_TEST {
        return Err(format!("expected an actionable packet: {json}"));
    }
    let recommended_name = packet["recommended_test"]["name"]
        .as_str()
        .ok_or_else(|| format!("packet has no recommended test name: {json}"))?;
    assert_eq!(
        packet["suggested_test_command"],
        serde_json::Value::String(format!("cargo test {recommended_name}"))
    );
    // The named test does not exist yet, so the command must not read as
    // one that works right now.
    assert_eq!(
        packet["suggested_test_command_status"],
        "runnable_after_the_suggested_test_exists"
    );
    Ok(())
}

/// #4330: an actionable seam packet states the edit cage its repair will
/// enforce. The `allowed_edit_surface` field is the exact source the cage
/// authority consumes (`edit_cage_policy_from_packet` prefers it over
/// `recommended_test.file`), so it must equal the recommended test file —
/// a hand-maintained copy would let the packet promise a different edit
/// surface than the attempt enforces.
#[test]
fn actionable_packet_states_the_edit_cage_it_will_enforce() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    let value = parsed_envelope(&json)?;
    let packet = &value["packets"][0];
    let recommended_file = packet["recommended_test"]["file"]
        .as_str()
        .ok_or_else(|| format!("packet has no recommended test file: {json}"))?;
    assert_eq!(
        packet["allowed_edit_surface"],
        serde_json::json!([recommended_file]),
        "allowed_edit_surface must be derived from the recommended test file: {json}"
    );
    // The production file whose behavior changed is named as forbidden,
    // mirroring the gap packets' derivation.
    assert_eq!(
        packet["forbidden_files"],
        serde_json::json!(["src/pricing.rs"]),
        "forbidden_files must name the production file: {json}"
    );
    let must_not_change: Vec<String> = packet["must_not_change"]
        .as_array()
        .ok_or_else(|| format!("packet has no must_not_change: {json}"))?
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .ok_or_else(|| format!("non-string must_not_change entry: {json}"))
                .map(str::to_string)
        })
        .collect::<Result<_, String>>()?;
    assert!(
        must_not_change
            .iter()
            .any(|entry| entry == EDIT_CAGE_PRODUCTION_STATEMENT),
        "must_not_change must carry the production-code statement: {must_not_change:?}"
    );
    assert!(
        must_not_change
            .iter()
            .any(|entry| entry.starts_with(EDIT_CAGE_TERMINALITY_WARNING)),
        "must_not_change must carry the terminality warning: {must_not_change:?}"
    );
    Ok(())
}

/// #4330: an inspection packet allows no edits at all — an empty surface
/// is honest, and the cage authority fails closed on it before any
/// attempt could start.
#[test]
fn inspection_packet_carries_an_empty_edit_surface() -> Result<(), String> {
    let mut entry = weakly_gripped_classified();
    entry.class = SeamGripClass::Opaque;
    let json = render_agent_seam_packets_json(&[entry], None);
    let value = parsed_envelope(&json)?;
    let packet = &value["packets"][0];
    if packet["task"] != "inspect_static_limitation" {
        return Err(format!("expected an inspection packet: {json}"));
    }
    assert_eq!(
        packet["allowed_edit_surface"],
        serde_json::json!([]),
        "inspection packet must allow no edits: {json}"
    );
    Ok(())
}

/// #13204: the card, the packet and MCP read the selected proposal
/// through one projection, so they agree on kind and file; a seam with no
/// proposal projects none in any of them and MCP keeps its plain verdict.
#[test]
fn selected_proposal_reads_the_same_in_card_packet_and_mcp() -> Result<(), String> {
    use crate::analysis::new_test_target::SelectedProposal;
    use crate::analysis::repair_route::{
        NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission, NewTestTargetProposal,
        repair_packet_eligibility,
    };
    use crate::app::repair_card::project_target;
    use crate::mcp::repair_admission::{SeamVerdict, inline_verdict};
    let missing = vec![MissingDiscriminatorFact {
        value: "amount >= discount_threshold".to_string(),
        reason: "no observed activation values for boundary predicate".to_string(),
        flow_sink: None,
        shape: crate::domain::DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }];
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    entry.evidence.missing_discriminators = missing.clone();
    let proposal = NewTestTargetProposal {
        kind: NewTestKind::Integration,
        file: PathBuf::from("tests/discounted_total.rs"),
        owner: "pricing::discounted_total".to_string(),
        provenance: NewTestProposalProvenance::ProducerOwned,
        workspace_identity: String::new(),
    };
    entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(proposal.clone()),
        region: None,
        blocker: None,
        owner_inline_region: None,
    });
    assert!(
        is_safe_for_repair_packet(&entry),
        "the fixture must be route-ready"
    );
    let selected = SelectedProposal::from_proposal(&proposal);

    let packet = recommended_test_for(&entry);
    assert_eq!(packet.file, selected.file);
    assert_eq!(
        packet.target_kind,
        RecommendedTestTargetKind::NewIntegrationTest
    );

    let readiness = repair_packet_eligibility(&entry).readiness;
    match project_target(&readiness.target_selection) {
        Some(crate::domain::RepairCardTarget::Proposed {
            file,
            proposal_kind,
            ..
        }) => {
            assert_eq!(file, selected.file);
            assert_eq!(
                proposal_kind,
                crate::domain::RepairCardProposedTestKind::Integration
            );
        }
        other => return Err(format!("the card must project the proposal: {other:?}")),
    }

    let seam_id = entry.seam.id().as_str().to_string();
    assert_eq!(
        inline_verdict(&seam_id, std::slice::from_ref(&entry)),
        SeamVerdict::AdmittedProposed(selected.clone())
    );

    // An InlineUnit proposal reads the same kind and file in the card and
    // packet, and MCP also carries the governed module its admission
    // captured.
    let mut inline = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    inline.evidence.missing_discriminators = entry.evidence.missing_discriminators.clone();
    let inline_proposal = NewTestTargetProposal {
        kind: NewTestKind::InlineUnit,
        file: PathBuf::from("src/pricing.rs"),
        owner: "pricing::discounted_total".to_string(),
        provenance: NewTestProposalProvenance::ProducerOwned,
        workspace_identity: String::new(),
    };
    inline.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(inline_proposal.clone()),
        region: Some(
            crate::analysis::new_test_target::InlineTestRegionAuthority {
                file: PathBuf::from("src/pricing.rs"),
                module_name: "tests".to_string(),
                parent_modules: Vec::new(),
                body_start: 0,
                close_brace_start: 0,
                source_digest: String::new(),
            },
        ),
        blocker: None,
        owner_inline_region: None,
    });
    let inline_selected = SelectedProposal::from_proposal(&inline_proposal);
    assert_eq!(recommended_test_for(&inline).file, inline_selected.file);
    match project_target(
        &repair_packet_eligibility(&inline)
            .readiness
            .target_selection,
    ) {
        Some(crate::domain::RepairCardTarget::Proposed {
            file,
            proposal_kind,
            ..
        }) => {
            assert_eq!(file, inline_selected.file);
            assert_eq!(
                proposal_kind,
                crate::domain::RepairCardProposedTestKind::InlineUnit
            );
        }
        other => {
            return Err(format!(
                "the card must project the inline proposal: {other:?}"
            ));
        }
    }
    assert_eq!(
        inline_verdict(inline.seam.id().as_str(), std::slice::from_ref(&inline)),
        SeamVerdict::AdmittedProposed(inline_selected.with_module(Some("tests")))
    );

    // Negative: with no proposal nothing projects, and MCP keeps `Admitted`.
    let mut bare = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    bare.evidence.missing_discriminators = missing;
    assert_eq!(
        recommended_test_for(&bare).target_kind,
        RecommendedTestTargetKind::Unresolved
    );
    let bare_readiness = repair_packet_eligibility(&bare).readiness;
    assert_eq!(project_target(&bare_readiness.target_selection), None);
    assert_eq!(
        inline_verdict(&seam_id, std::slice::from_ref(&bare)),
        SeamVerdict::Admitted
    );
    Ok(())
}

/// A producer-owned inline-module proposal names a production file. It
/// must never ride an actionable packet: advertising it as
/// `allowed_edit_surface` alongside the must-not-change production
/// statement would promise an edit surface the cage's own policy forbids,
/// so the seam renders as inspection-only with an empty surface.
#[test]
fn inline_module_proposal_packet_is_inspection_only_without_an_edit_surface() -> Result<(), String>
{
    use crate::analysis::repair_route::{
        NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission, NewTestTargetProposal,
    };
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount >= discount_threshold".to_string(),
        reason: "no observed activation values for boundary predicate".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(NewTestTargetProposal {
            kind: NewTestKind::InlineUnit,
            file: PathBuf::from("src/pricing.rs"),
            owner: "pricing::discounted_total".to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        region: None,
        blocker: None,
        owner_inline_region: None,
    });
    // Pin both preconditions so the demotion below is attributable to the
    // non-test recommended target, not to route readiness.
    assert!(
        is_safe_for_repair_packet(&entry),
        "fixture must be route-ready so only the surface check demotes it"
    );
    assert_eq!(
        recommended_test_for(&entry).file.replace('\\', "/"),
        "src/pricing.rs",
        "fixture must recommend the production-file inline module"
    );
    let json = render_agent_seam_packets_json(&[entry], None);
    let value = parsed_envelope(&json)?;
    let packet = &value["packets"][0];
    if packet["task"] != "inspect_static_limitation" {
        return Err(format!(
            "a production-file inline proposal must not advertise an actionable edit surface: {json}"
        ));
    }
    assert_eq!(
        packet["allowed_edit_surface"],
        serde_json::json!([]),
        "the inspection packet must allow no edits: {json}"
    );
    Ok(())
}

/// #5210: the same inline proposal, with the owner file's one governed
/// inline module recorded, is actionable. The packet's edit surface is
/// that production file, it is no longer forbidden, and `must_not_change`
/// states the module confinement the cage enforces.
#[test]
fn inline_module_proposal_with_a_recorded_region_is_actionable_and_confined() -> Result<(), String>
{
    use crate::analysis::new_test_target::InlineTestRegionAuthority;
    use crate::analysis::repair_route::{
        NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission, NewTestTargetProposal,
    };
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "amount >= discount_threshold".to_string(),
        reason: "no observed activation values for boundary predicate".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    let region = InlineTestRegionAuthority {
        file: PathBuf::from("src/pricing.rs"),
        module_name: "tests".to_string(),
        parent_modules: Vec::new(),
        body_start: 0,
        close_brace_start: 0,
        source_digest: String::new(),
    };
    entry.evidence.new_test_target = Some(NewTestTargetAdmission {
        proposal: Some(NewTestTargetProposal {
            kind: NewTestKind::InlineUnit,
            file: PathBuf::from("src/pricing.rs"),
            owner: "pricing::discounted_total".to_string(),
            provenance: NewTestProposalProvenance::ProducerOwned,
            workspace_identity: String::new(),
        }),
        region: Some(region.clone()),
        blocker: None,
        owner_inline_region: Some(region),
    });
    let json = render_agent_seam_packets_json(&[entry], None);
    let value = parsed_envelope(&json)?;
    let packet = &value["packets"][0];
    if packet["task"] != TASK_WRITE_TARGETED_TEST {
        return Err(format!("expected an actionable packet: {json}"));
    }
    assert_eq!(
        packet["allowed_edit_surface"],
        serde_json::json!(["src/pricing.rs"])
    );
    assert_eq!(packet["forbidden_files"], serde_json::json!([]));
    let confinement = inline_test_module_edit_statement("src/pricing.rs", "tests");
    assert!(
        packet["must_not_change"]
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| entry == &confinement)),
        "must_not_change must state the inline module confinement: {json}"
    );
    // The cage authority reads the same packet and confines the target.
    let policy = crate::app::repair_attempt::edit_cage_policy_from_packet(
        &json,
        packet["seam_id"].as_str().unwrap_or_default(),
    )?;
    assert!(policy.inline_test_module_target);
    Ok(())
}

#[test]
fn prepared_packet_continuation_preserves_required_python_authorization() -> Result<(), String> {
    let entry = weakly_gripped_classified();
    let suffix = crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX;
    for authorization_suffix in [None, Some(suffix)] {
        let rendered = render_agent_seam_packet_json_with_context(
            &entry,
            PacketCommandContext::Prepared {
                root: "/selected root",
                attempt_id: "repair-attempt-selected",
                authorization_suffix,
            },
        );
        let value: serde_json::Value =
            serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        let command = value
            .pointer("/next/repair_after_command")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "missing prepared continuation".to_string())?;
        // Host-aware quoting (#7729).
        if !command.contains(&format!(
            "--root {}",
            crate::agent::loop_commands::shell_arg("/selected root")
        )) || !command.contains("--attempt repair-attempt-selected")
            || command.contains("--seam-id")
            || !command.contains("--phase after")
            || command.ends_with(suffix) != authorization_suffix.is_some()
        {
            return Err(format!(
                "incorrect prepared authorization continuation: {command}"
            ));
        }
        for field in [
            "before_snapshot_command",
            "after_snapshot_command",
            "analysis_outcome_command",
            "verify_after_edit",
            "receipt_after_verify",
        ] {
            if value.pointer(&format!("/next/{field}")) != Some(&serde_json::Value::Null) {
                return Err(format!("prepared packet retained incompatible {field}"));
            }
        }
    }
    Ok(())
}

/// A prepared packet's after phase verifies against the attempt's
/// retained before snapshot, so the packet advertises no independent
/// verify route: its embedded record keeps every verify projection null
/// and names no snapshot-family path, while `repair_after_command` stays
/// the only continuation (#4379). Naming the repository-global workflow
/// snapshot instead would let an orchestrator verify against a baseline
/// another attempt can overwrite.
#[test]
fn prepared_packet_evidence_record_names_no_independent_verify_route() -> Result<(), String> {
    let entry = weakly_gripped_classified();
    let rendered = render_agent_seam_packet_json_with_context(
        &entry,
        PacketCommandContext::Prepared {
            root: "/selected root",
            attempt_id: "repair-attempt-selected",
            authorization_suffix: None,
        },
    );
    let value: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    let record = value
        .pointer("/packets/0/evidence_record")
        .ok_or_else(|| format!("missing packet evidence_record in: {rendered}"))?;
    for pointer in [
        "/recommendation/verify_command",
        "/canonical_item/verify_command",
        "/canonical_item/command_specs/verify",
    ] {
        assert_eq!(
            record.pointer(pointer),
            Some(&serde_json::Value::Null),
            "{pointer} must stay null for a prepared packet: {record}"
        );
    }
    for snapshot in [
        WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
        "target/ripr/pilot/repo-exposure.json",
        "target/ripr/pilot/after.repo-exposure.json",
    ] {
        assert!(
            !record.to_string().contains(snapshot),
            "prepared record must not name the snapshot {snapshot}: {record}"
        );
    }
    assert!(
        value.pointer("/next/repair_after_command").is_some(),
        "prepared packet must still carry its repair continuation: {rendered}"
    );
    Ok(())
}

#[test]
fn single_actionable_envelope_carries_the_whole_loop_including_a_seam_receipt() -> Result<(), String>
{
    let entry = weakly_gripped_classified();
    let seam_id = entry.seam.id().as_str().to_string();
    let json = render_agent_seam_packets_json(&[entry], None);
    let value = parsed_envelope(&json)?;
    let next = &value["next"];
    // Every command is the shared loop-command template, not a
    // hand-written duplicate of it. #4330: the before snapshot is the
    // plain template command — no POSIX-only prepare prefix.
    assert_eq!(
        next["before_snapshot_command"],
        serde_json::Value::String(check_repo_exposure_command(
            ".",
            "draft",
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT
        ))
    );
    assert!(
        !next["before_snapshot_command"]
            .as_str()
            .unwrap_or_default()
            .contains("mkdir"),
        "before snapshot command must not embed a POSIX-only prepare prefix"
    );
    assert_eq!(
        next["after_snapshot_command"],
        serde_json::Value::String(check_repo_exposure_command(
            ".",
            "draft",
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT
        ))
    );
    assert_eq!(
        next["verify_after_edit"],
        serde_json::Value::String(agent_verify_command(
            ".",
            WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
            WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
            Some(WORKFLOW_AGENT_VERIFY_ARTIFACT),
        ))
    );
    assert_eq!(
        next["receipt_after_verify"],
        serde_json::Value::String(agent_receipt_command(
            ".",
            WORKFLOW_AGENT_VERIFY_ARTIFACT,
            seam_id.as_str(),
            Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
        ))
    );
    // The verify step must write the artifact the receipt step reads, or
    // the loop does not compose. Issue #3872: the redirect anchors at
    // the resolved --root, so the composition check names the anchored
    // absolute write (which still lands on the artifact the receipt
    // reads, by the anchor rule pinned in loop_commands tests).
    let verify = next["verify_after_edit"]
        .as_str()
        .ok_or_else(|| format!("verify command missing: {json}"))?;
    let receipt = next["receipt_after_verify"]
        .as_str()
        .ok_or_else(|| format!("receipt command missing: {json}"))?;
    let anchored_verify = shell_arg(&anchored_redirect_target(
        ".",
        WORKFLOW_AGENT_VERIFY_ARTIFACT,
    ));
    assert!(
        verify.ends_with(&format!("> {anchored_verify}")),
        "verify command does not write the verify artifact: {verify}"
    );
    assert!(
        receipt.contains(&format!("--verify-json {WORKFLOW_AGENT_VERIFY_ARTIFACT}")),
        "receipt command does not read the verify artifact: {receipt}"
    );
    Ok(())
}

#[test]
fn mixed_actionable_and_limitation_envelope_leaves_the_seam_receipt_null() -> Result<(), String> {
    let mut limitation = weakly_gripped_classified();
    limitation.class = SeamGripClass::Opaque;
    let value = parsed_envelope(&render_agent_seam_packets_json(
        &[weakly_gripped_classified(), limitation],
        None,
    ))?;
    assert_eq!(value["packets_total"], 2);
    assert!(value["next"]["verify_after_edit"].is_string());
    assert!(
        value["next"]["receipt_after_verify"].is_null(),
        "mixed envelope must not name the actionable packet's receipt"
    );
    Ok(())
}

#[test]
fn multi_seam_envelope_leaves_the_seam_scoped_receipt_null() -> Result<(), String> {
    let json = render_agent_seam_packets_json(
        &[weakly_gripped_classified(), second_actionable_classified()],
        None,
    );
    let value = parsed_envelope(&json)?;
    if value["packets_total"] != 2 {
        return Err(format!("expected two actionable packets: {json}"));
    }
    assert!(value["next"]["verify_after_edit"].is_string());
    // `ripr agent receipt` names one seam; a repo-wide envelope cannot.
    assert!(
        value["next"]["receipt_after_verify"].is_null(),
        "repo-wide envelope must not name one seam's receipt: {json}"
    );
    Ok(())
}

#[test]
fn static_limitation_only_envelope_keeps_its_current_shape() -> Result<(), String> {
    let mut entry = weakly_gripped_classified();
    entry.class = SeamGripClass::Opaque;
    let json = render_agent_seam_packets_json(&[entry], None);
    let value = parsed_envelope(&json)?;
    if value["packets"][0]["task"] != "inspect_static_limitation" {
        return Err(format!("expected a static-limitation packet: {json}"));
    }
    assert!(
        value.get("next").is_none(),
        "an envelope with no targeted-test packet has no loop to close: {json}"
    );
    assert!(value["packets"][0].get("suggested_test_command").is_none());
    assert!(
        value["packets"][0]
            .get("suggested_test_command_status")
            .is_none()
    );
    assert_eq!(
        value["packets"][0]["assertion_shape"]["state"],
        "unresolved"
    );
    assert!(value["packets"][0]["assertion_shape"]["example"].is_null());
    assert_eq!(
        value["packets"][0]["assertion_shape"]["reason"],
        "static_limitation_blocks_derivation"
    );
    assert_eq!(
        value["packets"][0]["assertion_shape"]["recovery"],
        "no_recovery_available"
    );
    Ok(())
}

#[test]
fn empty_envelope_carries_no_loop_commands() -> Result<(), String> {
    let value = parsed_envelope(&render_agent_seam_packets_json(&[], None))?;
    assert!(value.get("next").is_none());
    Ok(())
}

#[test]
fn repo_packet_marks_diff_outcome_not_applicable() -> Result<(), String> {
    let value = parsed_envelope(&render_agent_seam_packets_json(&[], None))?;
    assert_eq!(value["analysis_outcome_status"], "not_applicable");
    assert_eq!(value["analysis_outcome"], Value::Null);
    Ok(())
}

#[test]
fn diff_packet_copies_complete_zero_outcome_and_digest() -> Result<(), String> {
    let outcome = complete_zero_outcome()?;
    let value = parsed_envelope(&render_agent_seam_packets_json_with_causal_and_outcome(
        &[],
        None,
        None,
        Some(&outcome),
        true,
        None,
    ))?;
    assert_eq!(value["analysis_outcome_status"], "complete");
    assert_eq!(value["analysis_outcome"]["analysis_complete"], true);
    assert_eq!(
        value["analysis_outcome"]["outcome"]["kind"],
        "complete_no_findings"
    );
    assert_eq!(
        value["analysis_outcome"]["semantic_digest"],
        outcome.semantic_digest()?
    );
    assert_eq!(value["run_status"], "complete");
    Ok(())
}

#[test]
fn diff_packet_preserves_unsupported_outcome_as_incomplete() -> Result<(), String> {
    let outcome = unsupported_outcome()?;
    let value = parsed_envelope(&render_agent_seam_packets_json_with_causal_and_outcome(
        &[],
        None,
        None,
        Some(&outcome),
        true,
        None,
    ))?;
    assert_eq!(value["analysis_outcome_status"], "incomplete");
    assert_eq!(value["analysis_outcome"]["analysis_complete"], false);
    assert_eq!(
        value["analysis_outcome"]["outcome"]["kind"],
        "unsupported_input"
    );
    assert_eq!(
        value["analysis_outcome"]["outcome"]["limitations"][0]["recovery"]["kind"],
        "enable_language"
    );
    Ok(())
}

#[test]
fn diff_packet_marks_missing_producer_outcome_incomplete() -> Result<(), String> {
    let value = parsed_envelope(&render_agent_seam_packets_json_with_causal_and_outcome(
        &[],
        None,
        None,
        None,
        true,
        None,
    ))?;
    assert_eq!(value["analysis_outcome_status"], "missing");
    assert_eq!(value["analysis_outcome"], Value::Null);
    assert!(value["analysis_outcome_error"].as_str().is_some());
    Ok(())
}

#[test]
fn empty_input_emits_well_formed_json() {
    let json = render_agent_seam_packets_json(&[], None);
    assert!(json.contains("\"packets_total\": 0"));
    assert!(json.contains("\"packets\": []"));
    assert!(json.contains("\"schema_version\": \"0.5\""));
}

#[test]
fn suggested_assertion_for_predicate_boundary_uses_owner_and_missing_value() {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    // owner short name is `discounted_total`.
    assert!(
        json.contains(
            "assert_eq!(discounted_total(/* boundary input where amount >= discount_threshold */"
        ),
        "expected templated assert_eq! suggestion: {json}"
    );
}

/// The boundary fixture re-shaped as the bytesize repro from #5357.
fn weakly_gripped_with_owner_call(owner_call: OwnerCallShape) -> ClassifiedSeam {
    let mut entry = weakly_gripped_classified();
    entry.seam = entry.seam.with_owner_call(owner_call);
    entry
}

/// #5357: every renderer reads the one call shape, so the JSON packet,
/// the editor/pilot suggested assertion and the brief outline agree.
/// Before the fix all three printed `discounted_total(..)` for a method.
#[test]
fn suggested_assertion_uses_method_syntax_for_self_receiver_owner() {
    let entry = weakly_gripped_with_owner_call(OwnerCallShape::Method {
        self_type: "Pricing".to_string(),
    });
    let expected = "assert_eq!(/* Pricing value */.discounted_total(/* boundary input where amount >= discount_threshold */), /* expected */)";
    assert_eq!(
        suggested_assertion_for_classified_seam(&entry).as_deref(),
        Some(expected)
    );
    assert_eq!(
        targeted_test_brief_outline_for_classified_seam(&entry).assertion_shape,
        expected
    );
    let json = render_agent_seam_packets_json(std::slice::from_ref(&entry), None);
    assert!(
        json.contains(&json_escape(expected)),
        "packet must carry the method call: {json}"
    );
    assert!(
        !json.contains("assert_eq!(discounted_total("),
        "packet must not present a free call for a method: {json}"
    );
}

#[test]
fn suggested_assertion_uses_type_path_for_associated_owner() {
    let entry = weakly_gripped_with_owner_call(OwnerCallShape::Associated {
        self_type: "Pricing".to_string(),
    });
    assert_eq!(
        suggested_assertion_for_classified_seam(&entry).as_deref(),
        Some(
            "assert_eq!(Pricing::discounted_total(/* boundary input where amount >= discount_threshold */), /* expected */)"
        )
    );
}

/// An unestablished call shape keeps the concrete boundary guidance (the
/// actionability flip is unchanged) but names the owner in a comment
/// instead of presenting a call that may not compile.
#[test]
fn suggested_assertion_names_owner_without_call_when_shape_unknown() {
    let entry = weakly_gripped_with_owner_call(OwnerCallShape::Unknown);
    assert!(assertion_shape_for_entry(&entry).is_concrete());
    let suggestion = suggested_assertion_for_classified_seam(&entry).unwrap_or_default();
    assert_eq!(
        suggestion,
        "assert_eq!(/* call discounted_total (receiver or path not established) with boundary input where amount >= discount_threshold */, /* expected */)"
    );
    assert!(!suggestion.contains("discounted_total("), "{suggestion}");
}

// -- Pilot seam budget disclosure tests ----------------------------------

#[test]
fn no_limit_info_emits_run_status_complete() -> Result<(), String> {
    let json = render_agent_seam_packets_json(&[weakly_gripped_classified()], None);
    let doc: serde_json::Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    assert_eq!(doc["run_status"], "complete", "{doc}");
    assert!(doc.get("limitations").is_none(), "{doc}");
    let packets = doc["packets"]
        .as_array()
        .ok_or("packets must be an array")?;
    assert_eq!(packets.len(), 1, "{doc}");
    assert_eq!(doc["packets_total"], packets.len(), "{doc}");
    Ok(())
}

#[test]
fn limit_info_emits_run_status_seam_limit_applied_and_disclosure() {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    let limit_info = SeamLimitInfo {
        analyzed: 2_000,
        total: 23_113,
        source: SeamLimitSource::Default,
    };
    let json = render_agent_seam_packets_json(
        &[weakly_gripped_classified()],
        Some(RepoExposureLimit::PilotBudget(&limit_info)),
    );
    assert!(
        json.contains("\"run_status\": \"seam_limit_applied\""),
        "expected run_status=seam_limit_applied: {json}"
    );
    assert!(
        json.contains("\"limitations\""),
        "expected limitations block when limit_info is Some: {json}"
    );
    assert!(
        json.contains("\"category\": \"pilot_seam_budget_applied\""),
        "expected pilot_seam_budget_applied category: {json}"
    );
    assert!(
        json.contains("\"seams_analyzed\": 2000"),
        "expected seams_analyzed in disclosure: {json}"
    );
    assert!(
        json.contains("\"seams_total\": 23113"),
        "expected seams_total in disclosure: {json}"
    );
    assert!(
        json.contains("\"control\": \"RIPR_PILOT_SEAM_BUDGET\""),
        "expected RIPR_PILOT_SEAM_BUDGET as control: {json}"
    );
    assert!(
        json.contains("\"limit_source\": \"default\""),
        "expected limit_source=default: {json}"
    );
}

#[test]
fn limit_info_configured_source_emits_configured_repair_route() -> Result<(), String> {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};
    let limit_info = SeamLimitInfo {
        analyzed: 500,
        total: 1_000,
        source: SeamLimitSource::Configured,
    };
    let json =
        render_agent_seam_packets_json(&[], Some(RepoExposureLimit::PilotBudget(&limit_info)));
    let doc: serde_json::Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    assert_eq!(doc["run_status"], "seam_limit_applied", "{doc}");
    assert_eq!(
        doc["limitations"],
        serde_json::json!([{
            "category": "pilot_seam_budget_applied",
            "seams_analyzed": 500,
            "seams_total": 1_000,
            "limit_source": "configured",
            "control": "RIPR_PILOT_SEAM_BUDGET",
            "repair_route": "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget, or raise it to render more seams in the pilot artifacts.",
        }]),
        "{doc}"
    );
    assert_eq!(doc["packets_total"], 0, "{doc}");
    assert_eq!(doc["packets"], serde_json::json!([]), "{doc}");
    Ok(())
}

// #7186: expected strings are authored independently of the shared
// authority; packet admission must not substitute its own denominator.
#[test]
fn packet_limit_disclosure_names_the_applied_cap() -> Result<(), String> {
    use crate::analysis::{SeamLimitInfo, SeamLimitSource};

    for (source, source_name, inventory, category, control, route) in [
        (
            SeamLimitSource::Default,
            "default",
            true,
            "repo_seam_limit_applied",
            "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
            "Set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`).",
        ),
        (
            SeamLimitSource::Configured,
            "configured",
            true,
            "repo_seam_limit_applied",
            "RIPR_REPO_EXPOSURE_SEAM_LIMIT",
            "Remove or raise RIPR_REPO_EXPOSURE_SEAM_LIMIT to analyze more seams, or scope the run to a change with `ripr check --base <REV>` (or `ripr check --diff <PATH>`).",
        ),
        (
            SeamLimitSource::Default,
            "default",
            false,
            "pilot_seam_budget_applied",
            "RIPR_PILOT_SEAM_BUDGET",
            "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget.",
        ),
        (
            SeamLimitSource::Configured,
            "configured",
            false,
            "pilot_seam_budget_applied",
            "RIPR_PILOT_SEAM_BUDGET",
            "Set RIPR_PILOT_SEAM_BUDGET=0 to disable the pilot artifact budget, or raise it to render more seams in the pilot artifacts.",
        ),
    ] {
        let info = SeamLimitInfo {
            analyzed: 2,
            total: 9,
            source,
        };
        let limit = if inventory {
            RepoExposureLimit::Inventory(&info)
        } else {
            RepoExposureLimit::PilotBudget(&info)
        };
        let subjects = [weakly_gripped_classified(), strongly_gripped_classified()];
        let rendered =
            render_agent_seam_packets_json_for_root(&subjects, Some(limit), None, ".", &[], None);
        let doc: serde_json::Value =
            serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        assert_eq!(doc["run_status"], "seam_limit_applied", "{doc}");
        assert_eq!(
            doc["limitations"],
            serde_json::json!([{
                "category": category,
                "seams_analyzed": 2,
                "seams_total": 9,
                "limit_source": source_name,
                "control": control,
                "repair_route": route,
            }]),
            "{doc}"
        );
        let packets = doc["packets"]
            .as_array()
            .ok_or("packets must be an array")?;
        assert_eq!(packets.len(), 1, "{doc}");
        assert_eq!(doc["packets_total"], packets.len(), "{doc}");
    }
    Ok(())
}

// RIPR-SPEC-0103 fixtures: error-seam exemplar kind-gate.

fn error_variant_seam() -> RepoSeam {
    seam_with(
        "auth::authenticate",
        SeamKind::ErrorVariant,
        crate::analysis::seams::RequiredDiscriminator::ErrorVariant {
            variant: "AuthError::RevokedToken".to_string(),
        },
        ExpectedSink::ErrorChannel,
    )
}

// Fixture 1 (+ fixture 6 static-language guard):
// ErrorVariant seam with ONLY a success-path Strong exact_value related test
// → nearest_strong_test_to_imitate == null  AND  current_grip == weakly_gripped.
#[test]
fn kind_gate_error_variant_seam_with_only_exact_value_strong_test_yields_null_exemplar()
-> Result<(), String> {
    let success_path_strong = related_test_with(
        "authenticate_succeeds",
        OracleKind::ExactValue,
        OracleStrength::Strong,
        crate::analysis::test_grip_evidence::RelationConfidence::High,
    );
    let classified = classified_with(
        error_variant_seam(),
        SeamGripClass::WeaklyGripped,
        vec![success_path_strong],
    );
    let json = render_agent_seam_packets_json(&[classified], None);
    for needle in [
        "\"current_grip\": \"weakly_gripped\"",
        "\"nearest_strong_test_to_imitate\": null",
    ] {
        if !json.contains(needle) {
            return Err(format!(
                "RIPR-SPEC-0103 fixture 1: expected {needle:?} in: {json}"
            ));
        }
    }
    // Fixture 6: static-language guard — no forbidden vocab in the rendered packet.
    let static_language_forbidden = [
        "killed", // ripr-allow: static-language: test guard — checking this word does not appear in rendered packet output
        "survived", // ripr-allow: static-language: test guard — checking this word does not appear in rendered packet output
        "untested", // ripr-allow: static-language: test guard — checking this word does not appear in rendered packet output
        "proven", // ripr-allow: static-language: test guard — checking this word does not appear in rendered packet output
        "adequate", // ripr-allow: static-language: test guard — checking this word does not appear in rendered packet output
    ];
    for forbidden in static_language_forbidden {
        if json.contains(forbidden) {
            return Err(format!(
                "RIPR-SPEC-0103 fixture 6 (static-language): forbidden word {forbidden:?} in: {json}"
            ));
        }
    }
    Ok(())
}

// Fixture 2 (must-not-over-withdraw control):
// PredicateBoundary seam with a Strong exact_value related test
// → that test IS still nominated (kind gate only withdraws when kind mismatches).
#[test]
fn kind_gate_predicate_boundary_seam_with_exact_value_strong_test_still_nominated()
-> Result<(), String> {
    let strong_exact_value = related_test_with(
        "below_threshold_has_no_discount",
        OracleKind::ExactValue,
        OracleStrength::Strong,
        crate::analysis::test_grip_evidence::RelationConfidence::High,
    );
    let seam = boundary_seam();
    let classified = classified_with(seam, SeamGripClass::WeaklyGripped, vec![strong_exact_value]);
    let json = render_agent_seam_packets_json(&[classified], None);
    if json.contains("\"nearest_strong_test_to_imitate\": null") {
        return Err(format!(
            "RIPR-SPEC-0103 fixture 2: predicate_boundary seam must nominate exact_value strong test, not null; got: {json}"
        ));
    }
    if !json.contains("\"name\": \"below_threshold_has_no_discount\"") {
        return Err(format!(
            "RIPR-SPEC-0103 fixture 2: expected nominated test name in: {json}"
        ));
    }
    Ok(())
}

// Fixture 3 (positive: kind matches):
// ErrorVariant seam whose related Strong test has oracle_kind ExactErrorVariant
// → that test IS nominated (kind matches → not withdrawn).
#[test]
fn kind_gate_error_variant_seam_with_exact_error_variant_strong_test_is_nominated()
-> Result<(), String> {
    let exact_error_variant_strong = related_test_with(
        "authenticate_revoked_token_returns_exact_variant",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
        crate::analysis::test_grip_evidence::RelationConfidence::High,
    );
    let classified = classified_with(
        error_variant_seam(),
        SeamGripClass::WeaklyGripped,
        vec![exact_error_variant_strong],
    );
    let json = render_agent_seam_packets_json(&[classified], None);
    if json.contains("\"nearest_strong_test_to_imitate\": null") {
        return Err(format!(
            "RIPR-SPEC-0103 fixture 3: ExactErrorVariant strong test must be nominated for ErrorVariant seam, not null; got: {json}"
        ));
    }
    if !json.contains("\"name\": \"authenticate_revoked_token_returns_exact_variant\"") {
        return Err(format!(
            "RIPR-SPEC-0103 fixture 3: expected nominated test name in: {json}"
        ));
    }
    Ok(())
}

// #3731 review: exemplar selection consumes the shared kind matcher, so
// a Strong GuardedResultMatch related test is now nominatable for an
// ErrorVariant seam (exactly-variant discrimination is graded in
// oracle_discriminates_seam; the kind gate only decides nomination).
#[test]
fn kind_gate_error_variant_seam_with_guarded_result_match_strong_test_is_nominated()
-> Result<(), String> {
    let guarded_strong = related_test_with(
        "authenticate_pins_revoked_token_via_guarded_match",
        OracleKind::GuardedResultMatch,
        OracleStrength::Strong,
        crate::analysis::test_grip_evidence::RelationConfidence::High,
    );
    let classified = classified_with(
        error_variant_seam(),
        SeamGripClass::WeaklyGripped,
        vec![guarded_strong],
    );
    let json = render_agent_seam_packets_json(&[classified], None);
    if json.contains("\"nearest_strong_test_to_imitate\": null") {
        return Err(format!(
            "#3731: GuardedResultMatch strong test must be nominated for ErrorVariant seam, not null; got: {json}"
        ));
    }
    if !json.contains("\"name\": \"authenticate_pins_revoked_token_via_guarded_match\"") {
        return Err(format!(
            "#3731: expected the guarded-match test nominated in: {json}"
        ));
    }
    Ok(())
}

// Fixture 4 (must-not-over-credit control):
// ErrorVariant seam with a Strong relational/whole-object test and NO ExactErrorVariant test
// → nearest_strong == null, grip stays weakly_gripped.
#[test]
fn kind_gate_error_variant_seam_with_relational_strong_test_yields_null_exemplar()
-> Result<(), String> {
    let relational_strong = related_test_with(
        "authenticate_always_fails_for_revoked",
        OracleKind::RelationalCheck,
        OracleStrength::Strong,
        crate::analysis::test_grip_evidence::RelationConfidence::High,
    );
    let classified = classified_with(
        error_variant_seam(),
        SeamGripClass::WeaklyGripped,
        vec![relational_strong],
    );
    let json = render_agent_seam_packets_json(&[classified], None);
    for needle in [
        "\"current_grip\": \"weakly_gripped\"",
        "\"nearest_strong_test_to_imitate\": null",
    ] {
        if !json.contains(needle) {
            return Err(format!(
                "RIPR-SPEC-0103 fixture 4: expected {needle:?} in: {json}"
            ));
        }
    }
    Ok(())
}

/// #12061: the packet's missing-oracle shape follows the receiver mode the
/// seam records, through the same `field_write_read` the hover and the
/// human step read.
#[test]
fn field_write_oracle_shape_follows_the_receiver_mode() {
    let shape = |borrows: Option<bool>| {
        let seam = RepoSeam::new(
            "src/req.rs",
            "req::Req::timeout",
            SeamKind::FieldConstruction,
            10,
            11,
            "self.timeout = t * 2",
            RequiredDiscriminator::FieldValue {
                field: "self.timeout = t * 2".to_string(),
            },
            ExpectedSink::ReturnValue,
        )
        .with_owner_borrows_receiver(borrows);
        missing_oracle_shape_for(
            seam.kind(),
            seam.expected_sink(),
            crate::analysis::field_write_read(&seam),
        )
    };
    assert!(shape(Some(true)).contains("the value the method was called on"));
    let by_value = shape(Some(false));
    assert!(
        by_value.contains("the value the call returns") && !by_value.contains("called on"),
        "{by_value}"
    );
    let unrecorded = shape(None);
    assert!(
        !unrecorded.contains("called on") && !unrecorded.contains("call returns"),
        "{unrecorded}"
    );
    // A struct-literal field keeps its own wording.
    assert!(
        missing_oracle_shape_for(SeamKind::FieldConstruction, ExpectedSink::ReturnValue, None)
            != by_value
    );
}

/// #11726: field-write assertion templates follow `field_write_read`, not
/// the returned-struct paste shape.
fn field_write_assertion_templates(borrows: Option<bool>) -> Vec<String> {
    let seam = RepoSeam::new(
        "src/req.rs",
        "req::Req::timeout",
        SeamKind::FieldConstruction,
        10,
        11,
        "self.timeout = t * 2",
        RequiredDiscriminator::FieldValue {
            field: "timeout".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
    .with_owner_borrows_receiver(borrows)
    .with_owner_call(OwnerCallShape::Method {
        self_type: "Req".to_string(),
    });
    suggested_assertions_for(
        seam.kind(),
        seam.owner(),
        seam.owner_call(),
        Some(seam.required_discriminator()),
        &TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Weak),
            observe: stage(StageState::Weak),
            discriminate: stage(StageState::No),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        crate::analysis::field_write_read(&seam),
        seam.expression(),
    )
}

#[test]
fn field_write_suggested_assertion_on_receiver_reads_mutated_field() {
    let templates = field_write_assertion_templates(Some(true));
    assert_eq!(
        templates,
        vec![
            "/* Req value */.timeout(/* input */); assert_eq!(/* Req value */.timeout, /* expected */);"
                .to_string()
        ]
    );
}

#[test]
fn field_write_suggested_assertion_on_call_result_when_self_by_value() {
    let templates = field_write_assertion_templates(Some(false));
    assert_eq!(
        templates,
        vec![
            "let result = /* Req value */.timeout(/* input */); assert_eq!(result.timeout, /* expected */);"
                .to_string()
        ]
    );
}

#[test]
fn field_write_suggested_assertion_without_recorded_receiver_mode_is_neutral() {
    let templates = field_write_assertion_templates(None);
    assert_eq!(
        templates,
        vec!["// assert the changed field after the call with an exact equality check".to_string()]
    );
}

#[test]
fn struct_field_construction_suggested_assertion_unchanged_without_field_write() {
    let seam = seam_with(
        "quote::build",
        SeamKind::FieldConstruction,
        RequiredDiscriminator::FieldValue {
            field: "quote.total".to_string(),
        },
        ExpectedSink::OutputField,
    );
    let entry = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());
    let templates = suggested_assertions_for(
        entry.seam.kind(),
        entry.seam.owner(),
        entry.seam.owner_call(),
        Some(entry.seam.required_discriminator()),
        &entry.evidence,
        crate::analysis::field_write_read(&entry.seam),
        entry.seam.expression(),
    );
    assert_eq!(
        templates,
        vec!["let result = build(/* input */); assert_eq!(result.field, /* expected */);"]
    );
}

#[test]
fn field_write_assertion_guidance_example_follows_receiver_mode() {
    let seam = RepoSeam::new(
        "src/req.rs",
        "req::Req::timeout",
        SeamKind::FieldConstruction,
        10,
        11,
        "self.timeout = t * 2",
        RequiredDiscriminator::FieldValue {
            field: "timeout".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
    .with_owner_borrows_receiver(Some(true))
    .with_owner_call(OwnerCallShape::Method {
        self_type: "Req".to_string(),
    });
    let entry = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());
    let shape = assertion_shape_for_entry(&entry);
    let example = shape.example();
    assert!(
        example.is_some_and(|example| {
            example.contains("assert_eq!(/* Req value */.timeout, /* expected */);")
                && !example.contains("let result =")
        }),
        "expected receiver field-write concrete example, got {:?}",
        example
    );
}

/// #16331: an assertion shape that quotes code in its own backticks keeps one
/// code span in the copyable packet's repair lines. The old single-backtick
/// wrapper closed at the first inner backtick and left the rest as stray
/// inline code in every Markdown renderer.
#[test]
fn gap_packet_repair_lines_fence_assertion_text_that_has_backticks() -> Result<(), String> {
    // Rust takes the new-test insertion route and other languages keep the
    // strengthen route; both render the assertion through `code_span`.
    for language in ["rust", "python"] {
        let mut record = typed_gap_record()?;
        record.language = language.to_string();
        let route = record
            .repair_route
            .as_mut()
            .ok_or_else(|| "expected typed repair route".to_string())?;
        route.route_kind = "StrengthenExistingTest".to_string();
        route.assertion_shape = Some("Assert the owner result at `years == 5` first".to_string());
        route.changed_behavior = Some("label(`a`)".to_string());

        let packet_json = render_agent_gap_record_packet_json("ledger.json", &record)?;
        let packet_value = serde_json::from_str::<serde_json::Value>(&packet_json)
            .map_err(|error| format!("packet JSON should parse: {error}"))?;
        let packet = packet_value["packets"]
            .as_array()
            .and_then(|packets| packets.first())
            .ok_or_else(|| format!("missing packet: {packet_json}"))?;
        let lines = packet["llm_guidance"]["copyable_packet"]["repair"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(
                packet["llm_guidance"]["copyable_packet"]["context"]
                    .as_array()
                    .into_iter()
                    .flatten(),
            )
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("``Assert the owner result at `years == 5` first``")),
            "{language}: no fenced assertion line in {lines:#?}"
        );
        // A single-backtick opener would close at the first inner backtick.
        for line in &lines {
            assert!(
                !line.contains(" `Assert the owner") && !line.contains(" `label("),
                "{language}: unfenced backtick text in {line:?}"
            );
        }
        let markdown = packet["llm_guidance"]["copyable_packet"]["markdown"]
            .as_str()
            .ok_or("missing markdown")?;
        assert!(
            !markdown.contains(" `Assert the owner") && !markdown.contains(" `label("),
            "{language}: unfenced backtick text in {markdown}"
        );
    }
    Ok(())
}

#[test]
fn structured_strengthen_route_keeps_its_kind_but_obeys_rust_insertion() -> Result<(), String> {
    for (language, file, expected_task) in [
        ("rust", "tests/pricing.rs", "write_targeted_test"),
        (
            "python",
            "tests/test_pricing.py",
            "strengthen_targeted_test",
        ),
    ] {
        let mut record = typed_gap_record()?;
        record.language = language.to_string();
        let route = record
            .repair_route
            .as_mut()
            .ok_or("missing fixture route")?;
        route.route_kind = "StrengthenExistingTest".to_string();
        route.target_file = Some(file.to_string());
        route.related_test = Some("nearby_test".to_string());
        if language == "rust" {
            // Guard the no-prose fallback: the raw classification must not
            // become the proposed edit when all three views need a directive.
            route.assertion_shape = None;
            route.changed_behavior = None;
        }
        let json = render_agent_gap_record_packet_json("ledger.json", &record)?;
        let json: serde_json::Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
        let p = &json["packets"][0];
        assert_eq!(p["repair_route"]["route_kind"], "StrengthenExistingTest");
        assert_eq!(p["task"], expected_task);
        let copyable = p["llm_guidance"]["copyable_packet"]["markdown"]
            .as_str()
            .ok_or("missing markdown")?;
        if language == "rust" {
            assert!(p["recommended_test"]["name"].is_null());
            assert!(copyable.contains("leave existing tests unchanged"));
            assert!(!copyable.contains("Strengthen the existing related test"));
            assert!(!copyable.contains("Add or strengthen this check"));
            assert!(copyable.contains("Do not use RIPR to generate tests"));
            for directive in [
                &p["repair_card"]["repair"],
                &p["llm_guidance"]["prompt"],
                &p["llm_guidance"]["copyable_packet"]["task"],
            ] {
                let action = directive.as_str().ok_or("missing action text")?;
                assert!(
                    action.contains("leave existing tests unchanged"),
                    "{action}"
                );
                assert!(!action.contains("StrengthenExistingTest"), "{action}");
            }
        } else {
            assert_eq!(p["recommended_test"]["name"], "nearby_test");
            assert!(copyable.contains("Strengthen the existing related test"));
            assert!(
                copyable
                    .contains("Do not generate tests or call external providers from this packet.")
            );
        }
    }
    Ok(())
}

#[test]
fn rust_packet_actions_use_the_normalized_single_edit_surface() -> Result<(), String> {
    for explicit in ["tests/pricing.rs::old_test", "../unrelated.rs"] {
        let mut record = typed_gap_record()?;
        let route = record
            .repair_route
            .as_mut()
            .ok_or("missing fixture route")?;
        route.route_kind = "StrengthenExistingTest".to_string();
        route.target_file = Some(explicit.to_string());
        route.related_test = Some("tests/pricing.rs::old_test".to_string());
        let json = render_agent_gap_record_packet_json("ledger.json", &record)?;
        let json: serde_json::Value = serde_json::from_str(&json).map_err(|err| err.to_string())?;
        let p = &json["packets"][0];
        assert_eq!(p["repair_route"]["target_file"], explicit);
        assert_eq!(p["recommended_test"]["file"], "tests/pricing.rs");
        assert_eq!(
            p["allowed_edit_surface"],
            serde_json::json!(["tests/pricing.rs"])
        );
        let copyable = p["llm_guidance"]["copyable_packet"]["markdown"]
            .as_str()
            .ok_or("missing markdown")?;
        assert!(
            copyable.contains("Repair target: tests/pricing.rs."),
            "{copyable}"
        );
        assert!(copyable.contains("in `tests/pricing.rs`"), "{copyable}");
        assert!(
            !copyable.contains("Repair target: tests/pricing.rs::"),
            "{copyable}"
        );
        assert!(!copyable.contains("../unrelated.rs"), "{copyable}");
    }
    Ok(())
}

/// #16331 follow-up to #17125: the Rust insertion action's "Focus the new
/// test on" line (no assertion shape) and the "Missing discriminator" context
/// line fence free text that carries its own backticks.
#[test]
fn rust_insertion_focus_and_discriminator_lines_fence_backtick_text() -> Result<(), String> {
    let mut record = typed_gap_record()?;
    let route = record
        .repair_route
        .as_mut()
        .ok_or_else(|| "expected typed repair route".to_string())?;
    route.route_kind = "StrengthenExistingTest".to_string();
    route.assertion_shape = None;
    route.changed_behavior = Some("label(`a`)".to_string());
    route.missing_discriminator = Some("value == `boundary` + 1".to_string());

    let packet_json = render_agent_gap_record_packet_json("ledger.json", &record)?;
    for expected in [
        "Focus the new test on ``label(`a`)``.",
        "Missing discriminator: ``value == `boundary` + 1``.",
    ] {
        assert!(
            packet_json.contains(expected),
            "missing {expected:?} in {packet_json}"
        );
    }
    for unfenced in ["on `label(", ": `value == `boundary"] {
        assert!(
            !packet_json.contains(unfenced),
            "unfenced {unfenced:?} in {packet_json}"
        );
    }
    Ok(())
}

/// #21103: a test matched only by a shared assertion word is a form to copy,
/// not a test of the changed function, and the packet says so.
#[test]
fn packet_says_when_the_test_to_imitate_does_not_call_the_changed_function() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::RelationReason;
    let warning = super::IMITATE_FORM_ONLY_NOTE;
    let mut entry = weakly_gripped_classified();
    let called = render_agent_seam_packets_json(&[entry.clone()], None);
    if called.contains(warning) {
        return Err(format!("a direct caller was called unrelated: {called}"));
    }
    for test in &mut entry.evidence.related_tests {
        std::sync::Arc::make_mut(test).relation_reason = RelationReason::AssertionTargetAffinity;
    }
    let unrelated = render_agent_seam_packets_json(&[entry], None);
    let packets: serde_json::Value =
        serde_json::from_str(&unrelated).map_err(|error| error.to_string())?;
    let packet = &packets["packets"][0];
    // Both places that name the test carry it: the nearest strong test, and
    // the pattern list `ripr pilot` prints under "Imitate:".
    for reason in [
        &packet["nearest_strong_test_to_imitate"]["reason"],
        &packet["patterns_to_imitate"][0]["reason"],
    ] {
        if !reason.as_str().is_some_and(|text| text.contains(warning)) {
            return Err(format!(
                "the unrelated test carries no warning: {reason} in {unrelated}"
            ));
        }
    }
    Ok(())
}

fn first_packet(rendered: &str) -> Result<serde_json::Value, String> {
    let value = serde_json::from_str::<serde_json::Value>(rendered)
        .map_err(|error| format!("packets should parse: {error}"))?;
    value["packets"]
        .get(0)
        .cloned()
        .ok_or_else(|| format!("missing packet: {rendered}"))
}

/// A Rust repair adds one new test function, so the related test is only a
/// model. Any other target is strengthened in place, and the packet, its queue
/// row and its prose must all say the same.
#[test]
fn only_a_rust_test_file_is_repaired_by_adding_a_new_test() -> Result<(), String> {
    for (language, target, inserts) in [
        ("rust", "tests/typed.rs", true),
        ("rust", "tests/typed.trycmd", false),
        ("python", "tests/test_typed.py", false),
    ] {
        let mut record = typed_gap_record()?;
        record.language = language.to_string();
        let route = record.repair_route.as_mut().ok_or("typed route")?;
        route.route_kind = "StrengthenExistingTest".to_string();
        route.target_file = Some(target.to_string());
        let case = format!("{language} {target}");

        let packet = first_packet(&render_agent_gap_record_packet_json(
            "ledger.json",
            &record,
        )?)?;
        let queued = first_packet(&render_agent_gap_record_queue_json(
            ".",
            "ledger.json",
            &[record],
            language,
            1,
        )?)?;
        let (task, name, reason) = if inserts {
            (
                "write_targeted_test",
                serde_json::Value::Null,
                "add one new focused test; leave existing tests unchanged",
            )
        } else {
            (
                "strengthen_targeted_test",
                serde_json::json!("typed_boundary"),
                "strengthen the existing weak related test",
            )
        };
        assert_eq!(packet["task"], task, "{case}");
        assert_eq!(queued["task"], task, "{case}");
        assert_eq!(packet["recommended_test"]["file"], target, "{case}");
        assert_eq!(packet["recommended_test"]["name"], name, "{case}");
        assert_eq!(packet["recommended_test"]["reason"], reason, "{case}");
        assert_eq!(queued["suggested_test_file"], target, "{case}");
        assert_eq!(queued["suggested_test_name"], name, "{case}");
        let repair = packet["repair_card"]["repair"].to_string();
        assert_eq!(
            repair.contains(RUST_INSERTION_ACTION),
            inserts,
            "{case}: {repair}"
        );
        assert!(
            repair.contains("assert_eq!(value, expected)"),
            "{case}: {repair}"
        );
        let copyable = packet["llm_guidance"]["copyable_packet"].to_string();
        assert_eq!(
            copyable.contains("Related test anchor (leave unchanged)"),
            inserts,
            "{case}: {copyable}"
        );
        assert_eq!(
            copyable.contains("Use repair route `StrengthenExistingTest`"),
            !inserts,
            "{case}: {copyable}"
        );
        assert!(
            !copyable.contains("Do not write or promote"),
            "{case}: {copyable}"
        );
    }
    Ok(())
}

/// A packet whose receipt already moved on must not be handed out again.
#[test]
fn a_receipt_movement_that_ends_the_gap_blocks_its_queue_packet() -> Result<(), String> {
    for (movement, blocked) in [
        ("unchanged", false),
        ("closed", true),
        ("resolved", true),
        (RECEIPT_STALE, true),
        (RECEIPT_GAP_MISMATCH, true),
    ] {
        let mut record = typed_gap_record()?;
        record.receipt = Some(crate::output::gap_decision_ledger::GapReceipt {
            movement: Some(movement.to_string()),
            ..crate::output::gap_decision_ledger::GapReceipt::default()
        });
        let queued = first_packet(&render_agent_gap_record_queue_json(
            ".",
            "ledger.json",
            &[record],
            "rust",
            1,
        )?)?;
        assert_eq!(
            queued["queue_state"] == "blocked_stale",
            blocked,
            "{movement}"
        );
        assert_eq!(queued["staleness_status"] == "stale", blocked, "{movement}");
    }
    Ok(())
}

/// The edit surface is one file inside the workspace, or nothing.
#[test]
fn a_route_names_an_edit_surface_only_inside_the_workspace() {
    for (value, file) in [
        ("tests/pricing.rs", Some("tests/pricing.rs")),
        ("tests/pricing.rs::boundary", Some("tests/pricing.rs")),
        ("build.rs", Some("build.rs")),
        ("tests/pricing", Some("tests/pricing")),
        ("", None),
        ("boundary", None),
        ("/tmp/pricing.rs", None),
        ("./tests/pricing.rs", None),
        ("../other/tests/pricing.rs", None),
    ] {
        assert_eq!(gap_route_file_token(value).as_deref(), file, "{value:?}");
    }
}

/// An inline test edits the file that holds the owner, so that file cannot be
/// both allowed and forbidden.
#[test]
fn the_owner_file_is_forbidden_unless_it_is_the_edit_surface() -> Result<(), String> {
    for (target, forbidden) in [
        ("tests/typed.rs", serde_json::json!(["src/typed.rs"])),
        ("src/typed.rs", serde_json::json!([])),
    ] {
        let mut record = typed_gap_record()?;
        record
            .repair_route
            .as_mut()
            .ok_or("typed route")?
            .target_file = Some(target.to_string());
        let queued = first_packet(&render_agent_gap_record_queue_json(
            ".",
            "ledger.json",
            &[record],
            "rust",
            1,
        )?)?;
        assert_eq!(queued["allowed_edit_surface"], serde_json::json!([target]));
        assert_eq!(queued["forbidden_files"], forbidden, "{target}");
    }
    Ok(())
}

/// #22077: a root package whose workspace `default-members` omits it must still
/// get a suggested command Cargo runs for that package, not the defaults.
#[test]
fn suggested_test_command_targets_the_owning_package_manifest() -> Result<(), String> {
    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    std::fs::write(
        root.path().join("Cargo.toml"),
        "[package]\nname = \"rootpkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\
         [workspace]\nmembers = [\"crates/b\"]\ndefault-members = [\"crates/b\"]\n",
    )
    .map_err(|err| format!("write root Cargo.toml: {err}"))?;
    let entry = weakly_gripped_classified();
    let root_text = root.path().to_string_lossy().into_owned();
    let json = render_agent_seam_packet_json_with_context(
        &entry,
        PacketCommandContext::Standalone { root: &root_text },
    );
    let value = parsed_envelope(&json)?;
    let packet = &value["packets"][0];
    let recommended_name = packet["recommended_test"]["name"]
        .as_str()
        .ok_or_else(|| format!("packet has no recommended test name: {json}"))?;
    assert_eq!(
        packet["suggested_test_command"],
        serde_json::json!(format!(
            "cargo test --manifest-path Cargo.toml -p rootpkg {}",
            crate::agent::loop_commands::shell_arg(recommended_name)
        ))
    );
    Ok(())
}
