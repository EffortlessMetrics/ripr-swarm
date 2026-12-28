#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;
use crate::analysis::is_test_surface_path;
use crate::domain::DiscriminatorShape;

#[test]
fn consumer_evidence_state_preserves_wire_values_and_rejects_unknown_words() {
    for state in [
        EvidenceState::Actionable,
        EvidenceState::AlreadyObserved,
        EvidenceState::InternalOnly,
        EvidenceState::StaticLimitation,
        EvidenceState::Unknown,
    ] {
        let encoded = format!("\"{}\"", state.as_str());
        assert_eq!(
            serde_json::to_string(&state).ok().as_deref(),
            Some(encoded.as_str())
        );
        assert_eq!(
            serde_json::from_str::<EvidenceState>(&encoded).ok(),
            Some(state)
        );
    }
    let decoded = serde_json::from_str::<EvidenceState>("\"unsupported\"");
    assert!(
        matches!(decoded, Err(ref error) if error.to_string().contains("unknown variant")),
        "{decoded:?}"
    );
}
use crate::analysis::classify_seam;
use crate::analysis::repair_route::{
    RepairRouteState, RepairTargetSelection, repair_route_readiness,
};
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, RelationReason, TestGripEvidence, TestTargetEvidence,
};
use crate::domain::{
    Confidence, FlowSinkFact, FlowSinkKind, MissingDiscriminatorFact, OracleKind, ValueContext,
    ValueFact,
};
use std::collections::BTreeMap;
use std::path::PathBuf;

mod limitation_routes;

fn stage(state: StageState, summary: &str) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, summary)
}

fn test_target_fixture(name: &str, file: &str, line: usize) -> TestTargetEvidence {
    TestTargetEvidence::fixture(name, PathBuf::from(file).as_path(), line)
}

fn sample_classified(activate_state: StageState, class: SeamGripClass) -> ClassifiedSeam {
    let seam = RepoSeam::new(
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
    .with_owner_call(crate::analysis::seams::OwnerCallShape::Free);
    ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "below_threshold_has_no_discount".to_string(),
                file: PathBuf::from("tests/pricing_tests.rs"),
                line: 12,
                test_target: Some(test_target_fixture(
                    "below_threshold_has_no_discount",
                    "tests/pricing_tests.rs",
                    12,
                )),
                oracle_kind: OracleKind::BroadError,
                oracle_strength: OracleStrength::Weak,
                evidence_summary: "broad assertion".to_string(),
                relation_reason: RelationReason::DirectOwnerCall,
                relation_confidence: RelationConfidence::High,
            })],
            reach: stage(StageState::Yes, "owner is reached"),
            unresolved_reach_limit: None,
            activate: stage(activate_state, "activation evidence unavailable"),
            propagate: stage(StageState::Yes, "return value flow"),
            observe: stage(StageState::Yes, "assertion observes output"),
            discriminate: stage(StageState::Weak, "broad assertion misses boundary"),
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
                flow_sink: Some(FlowSinkFact {
                    kind: FlowSinkKind::ReturnValue,
                    text: "return discounted_total".to_string(),
                    line: 88,
                    owner: None,
                }),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class,
    }
}

fn sample_cross_language_classified(
    class: SeamGripClass,
    related_tests: Vec<RelatedTestGrip>,
) -> ClassifiedSeam {
    sample_cross_language_surface_classified(
        "src/jsc/Blob.rs",
        "Blob::from_js_without_defer_gc",
        "array_buffer.shared || array_buffer.resizable",
        class,
        related_tests,
    )
}

fn sample_cross_language_surface_classified(
    file: &str,
    owner: &str,
    expression: &str,
    class: SeamGripClass,
    related_tests: Vec<RelatedTestGrip>,
) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        file,
        owner,
        SeamKind::PredicateBoundary,
        42,
        88,
        expression,
        RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: related_tests.into_iter().map(std::sync::Arc::new).collect(),
            reach: stage(
                StageState::Yes,
                "binding seam is visible through external tests",
            ),
            unresolved_reach_limit: None,
            activate: stage(
                StageState::Yes,
                "configured binding route reaches the Rust seam",
            ),
            propagate: stage(StageState::Yes, "external call reaches the Rust boundary"),
            observe: stage(
                StageState::Weak,
                "external oracle path remains unresolved in Rust static evidence",
            ),
            discriminate: stage(StageState::Weak, "external discriminator is unresolved"),
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "resizable_array_buffer".to_string(),
                reason: "external TypeScript oracle visibility is unresolved".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class,
    }
}

fn external_typescript_related_test() -> RelatedTestGrip {
    external_language_related_test(
        "test/js/web/fetch/blob.test.ts",
        "TypeScript exact value oracle",
    )
}

fn external_language_related_test(file: &str, evidence_summary: &str) -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "blob copies shared buffers".to_string(),
        file: PathBuf::from(file),
        line: 41,
        test_target: None,
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: evidence_summary.to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    }
}

fn sample_call_presence_classified() -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/agent_paths.rs",
        "agent_paths::zq_call_presence_owner",
        SeamKind::CallPresence,
        1,
        1,
        "zq_render_target_token(path)",
        RequiredDiscriminator::CallSite {
            target: "zq_render_target_token".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    ClassifiedSeam {
        evidence: TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
                assertion_targets_non_function: None,
                test_name: "target_token_affinity_is_not_owner_call".to_string(),
                file: PathBuf::from("tests/target_affinity.rs"),
                line: 9,
                test_target: Some(test_target_fixture(
                    "target_token_affinity_is_not_owner_call",
                    "tests/target_affinity.rs",
                    9,
                )),
                oracle_kind: OracleKind::BroadError,
                oracle_strength: OracleStrength::Weak,
                evidence_summary: "assertion mentions call target token".to_string(),
                relation_reason: RelationReason::AssertionTargetAffinity,
                relation_confidence: RelationConfidence::Medium,
            })],
            reach: stage(StageState::Yes, "owner is reached"),
            unresolved_reach_limit: None,
            activate: stage(
                StageState::Unknown,
                "No direct owner call observed for value-insensitive seam `zq_render_target_token(path)`",
            ),
            propagate: stage(StageState::Yes, "call presence can propagate"),
            observe: stage(StageState::Yes, "assertion observes output"),
            discriminate: stage(StageState::Weak, "broad assertion mentions target"),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        seam,
        class: SeamGripClass::ActivationUnknown,
    }
}

fn sample_actionability(
    class: &str,
    reason: &str,
    has_concrete_guidance: bool,
) -> EvidenceRecordActionability {
    EvidenceRecordActionability {
        class: class.to_string(),
        reason: reason.to_string(),
        has_concrete_guidance,
        signals: EvidenceRecordActionabilitySignals {
            missing_discriminator: has_concrete_guidance,
            candidate_value: has_concrete_guidance,
            assertion_shape: has_concrete_guidance,
            related_test: has_concrete_guidance,
            recommended_test_target: has_concrete_guidance,
            verification_command: has_concrete_guidance,
        },
    }
}

fn sample_recommendation(reason: &str) -> EvidenceRecordRecommendation {
    EvidenceRecordRecommendation {
        action: "no_action".to_string(),
        reason: reason.to_string(),
        recommended_test: None,
        nearest_test_to_imitate: None,
        candidate_values: Vec::new(),
        assertion_shape: None,
        verify_command: None,
    }
}

fn sample_static_limitation(category: &str, repair_route: &str) -> EvidenceRecordStaticLimitation {
    EvidenceRecordStaticLimitation {
        stage: "observe".to_string(),
        state: "unknown".to_string(),
        reason: "helper hides assertion".to_string(),
        category: category.to_string(),
        repair_route: repair_route.to_string(),
    }
}

#[test]
fn evidence_record_fails_closed_without_producer_discriminator() {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let seam = RepoSeam::new(
        "src/config.rs",
        "config::build_options",
        SeamKind::FieldConstruction,
        42,
        88,
        "options.provider = provider",
        RequiredDiscriminator::FieldValue {
            field: "provider".to_string(),
        },
        ExpectedSink::OutputField,
    );
    entry.evidence.seam_id = seam.id().clone();
    entry.seam = seam;
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(record.actionability.class, "static_limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        json["static_limitations"][0]["category"],
        MISSING_DISCRIMINATOR_EVIDENCE_CATEGORY
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        MISSING_DISCRIMINATOR_EVIDENCE_REPAIR_ROUTE
    );
}

#[test]
fn evidence_record_accepts_same_file_inline_unit_test_target() {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).file =
        PathBuf::from("src/pricing.rs");
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target = Some(
        test_target_fixture("below_threshold_has_no_discount", "src/pricing.rs", 12),
    );

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(record.actionability.class, "actionable_assertion_upgrade");
    assert_eq!(json["canonical_item"]["gap_state"], "actionable");
    assert_ne!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        recommended_test_for(&entry).target_kind,
        crate::output::agent_seam_packets::RecommendedTestTargetKind::ExistingTest
    );
    assert!(
        !json["static_limitations"]
            .as_array()
            .is_some_and(|limitations| {
                limitations
                    .iter()
                    .any(|limitation| limitation["category"] == TEST_TARGET_PROVENANCE_CATEGORY)
            })
    );
}

#[test]
fn evidence_record_fails_closed_for_production_helper_test_target() {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).file =
        PathBuf::from("src/pricing_helper.rs");
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target = None;

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(record.actionability.class, "static_limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert!(
        json["static_limitations"]
            .as_array()
            .is_some_and(|limitations| {
                limitations
                    .iter()
                    .any(|limitation| limitation["category"] == TEST_TARGET_PROVENANCE_CATEGORY)
            })
    );
}

#[test]
fn evidence_record_names_owner_no_test_reaches_as_test_gap() {
    let mut entry = sample_classified(StageState::No, SeamGripClass::Ungripped);
    entry.evidence.related_tests.clear();
    entry.evidence.reach = stage(StageState::No, "no static test path");
    entry.evidence.observe = stage(StageState::No, "no reachable oracle");
    entry.evidence.discriminate = stage(StageState::No, "no reachable assertion");

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    // The flip stays fail-closed; only the limitation's framing changes.
    assert_eq!(record.actionability.class, "static_limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        json["static_limitations"][0]["category"],
        NO_TEST_REACHES_OWNER_CATEGORY
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        TEST_TARGET_PROVENANCE_REPAIR_ROUTE
    );
    assert!(
        json["static_limitations"][0]["reason"]
            .as_str()
            .is_some_and(
                |reason| reason.starts_with("no existing test reaches `pricing::discounted_total`")
            )
    );

    // A related test without a producer-owned target is still a target
    // provenance limitation, not an owner that no test reaches.
    let mut related = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    std::sync::Arc::make_mut(&mut related.evidence.related_tests[0]).test_target = None;
    let json = evidence_record_json_value(&evidence_record_for(&related, None));
    assert_eq!(
        json["static_limitations"][0]["category"],
        TEST_TARGET_PROVENANCE_CATEGORY
    );
}

#[test]
fn test_target_without_symbol_identity_is_unresolved() {
    let recommended = RecommendedTest {
        name: "discounted_total_boundary".to_string(),
        file: "src/pricing.rs".to_string(),
        target_kind: crate::output::agent_seam_packets::RecommendedTestTargetKind::ExistingTest,
        symbol_id: None,
        source: crate::output::agent_seam_packets::RecommendedTestSource::RelatedTestEvidence,
        reason: "same file but no producer-owned test node".to_string(),
    };

    assert!(!has_safe_test_target(&recommended));
}

#[test]
fn producer_route_matrix_uses_family_specific_evidence() {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let readiness = repair_route_readiness(&entry);
    assert_eq!(readiness.seam_id, entry.seam.id().as_str());
    assert!(readiness.canonical_gap_id.is_some());
    assert_eq!(
        readiness.authority_boundary,
        crate::analysis::repair_route::REPAIR_ROUTE_AUTHORITY_BOUNDARY
    );
    assert!(!readiness.required_evidence.is_empty());
    assert!(!readiness.present_evidence.is_empty());
    assert!(readiness.missing_evidence.is_empty());
    assert_eq!(readiness.state, RepairRouteState::Ready);
    assert!(matches!(
        readiness.target_selection,
        RepairTargetSelection::Existing(_)
    ));

    entry.evidence.missing_discriminators[0].value = "unrelated evidence".to_string();
    entry.class = classify_seam(&entry.seam, &entry.evidence);
    assert_eq!(
        repair_route_readiness(&entry).state,
        RepairRouteState::StaticLimitation
    );
    entry.evidence.missing_discriminators[0].value = "amount == discount_threshold".to_string();
    entry.class = classify_seam(&entry.seam, &entry.evidence);
    assert_eq!(
        repair_route_readiness(&entry).state,
        RepairRouteState::Ready,
        "producer equality facts with the same boundary operands remain actionable"
    );
    entry.evidence.missing_discriminators[0].value =
        "discount_threshold (equality boundary)".to_string();
    entry.class = classify_seam(&entry.seam, &entry.evidence);

    for (kind, required) in [
        (
            SeamKind::ErrorVariant,
            RequiredDiscriminator::ErrorVariant {
                variant: "PricingError::Threshold".to_string(),
            },
        ),
        (
            SeamKind::ReturnValue,
            RequiredDiscriminator::ReturnValue {
                description: "discounted total".to_string(),
            },
        ),
        (
            SeamKind::FieldConstruction,
            RequiredDiscriminator::FieldValue {
                field: "total".to_string(),
            },
        ),
        (
            SeamKind::MatchArm,
            RequiredDiscriminator::MatchArmTaken {
                arm: "Pricing::Discounted".to_string(),
            },
        ),
    ] {
        let discriminator_value = match &required {
            RequiredDiscriminator::ErrorVariant { variant }
            | RequiredDiscriminator::MatchArmTaken { arm: variant }
            | RequiredDiscriminator::FieldValue { field: variant }
            | RequiredDiscriminator::BoundaryValue {
                description: variant,
            }
            | RequiredDiscriminator::ReturnValue {
                description: variant,
            }
            | RequiredDiscriminator::Effect { sink: variant }
            | RequiredDiscriminator::CallSite { target: variant } => variant.clone(),
        };
        entry.seam = RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            kind,
            42,
            88,
            "changed behavior",
            required.clone(),
            ExpectedSink::ReturnValue,
        );
        entry.evidence.seam_id = entry.seam.id().clone();
        entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
            value: discriminator_value,
            reason: "exact family evidence".to_string(),
            flow_sink: None,
            shape: DiscriminatorShape::Other,
            drafted_boundary: None,
        }];
        entry.class = classify_seam(&entry.seam, &entry.evidence);
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::Ready
        );
        entry.evidence.missing_discriminators.clear();
        entry.class = classify_seam(&entry.seam, &entry.evidence);
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::StaticLimitation
        );
    }

    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "producer-owned fact".to_string(),
        reason: "exact family evidence".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target = None;
    entry.class = classify_seam(&entry.seam, &entry.evidence);
    let missing_target = repair_route_readiness(&entry);
    assert_eq!(missing_target.state, RepairRouteState::StaticLimitation);
    assert!(
        missing_target
            .missing_evidence
            .iter()
            .any(|evidence| evidence == "safe test target")
    );
    // #4216 row 2 review (F2): the projected limitation reason reads as
    // missing evidence, not as a bare noun list, because the review card
    // and the gate headline show it verbatim.
    let reasons = static_limitations_for(&entry)
        .into_iter()
        .map(|limitation| limitation.reason)
        .collect::<Vec<_>>();
    assert!(
        reasons.iter().any(|reason| {
            reason.starts_with("the repair route is missing evidence: ")
                && reason.ends_with("; safe test target")
        }),
        "{reasons:?}"
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target =
        Some(test_target_fixture(
            "below_threshold_has_no_discount",
            "tests/pricing_tests.rs",
            12,
        ));

    for kind in [SeamKind::SideEffect, SeamKind::CallPresence] {
        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target =
            Some(test_target_fixture(
                "below_threshold_has_no_discount",
                "tests/pricing_tests.rs",
                12,
            ));
        entry.seam = RepoSeam::new(
            "src/pricing.rs",
            "pricing::discounted_total",
            kind,
            42,
            88,
            "effect_or_call",
            if kind == SeamKind::SideEffect {
                RequiredDiscriminator::Effect {
                    sink: "pricing event sink".to_string(),
                }
            } else {
                RequiredDiscriminator::CallSite {
                    target: "pricing::record_discount".to_string(),
                }
            },
            ExpectedSink::SideEffect,
        );
        entry.evidence.seam_id = entry.seam.id().clone();
        entry.evidence.missing_discriminators.clear();
        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).oracle_kind =
            OracleKind::MockExpectation;
        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).oracle_strength =
            OracleStrength::Strong;
        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
            RelationReason::DirectOwnerCall;
        entry.evidence.observe = stage(StageState::Weak, "missing effect observation");
        entry.evidence.discriminate = stage(StageState::Weak, "missing effect discriminator");
        entry.class = classify_seam(&entry.seam, &entry.evidence);
        let readiness = repair_route_readiness(&entry);
        assert_eq!(
            readiness.state,
            RepairRouteState::Ready,
            "unexpected effect readiness: {readiness:?}"
        );

        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
            RelationReason::HelperOwnerCall;
        entry.class = classify_seam(&entry.seam, &entry.evidence);
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::StaticLimitation
        );
        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
            RelationReason::DirectOwnerCall;

        entry.evidence.observe = stage(StageState::Yes, "strong effect observation");
        entry.evidence.discriminate = stage(StageState::Yes, "strong effect discriminator");
        entry.class = classify_seam(&entry.seam, &entry.evidence);
        assert_eq!(entry.class, SeamGripClass::StronglyGripped);
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::AlreadyGripped
        );

        std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).test_target = None;
        entry.class = classify_seam(&entry.seam, &entry.evidence);
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::AlreadyGripped
        );
    }
}

#[test]
fn error_variant_producer_fact_reaches_canonical_packet_route() -> Result<(), String> {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::classify_boundary",
        SeamKind::ErrorVariant,
        9,
        88,
        "Err(PricingError::Other)",
        RequiredDiscriminator::ErrorVariant {
            variant: "PricingError::Other".to_string(),
        },
        ExpectedSink::ErrorChannel,
    );
    entry.evidence.seam_id = seam.id().clone();
    entry.seam = seam;
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: "PricingError::Other".to_string(),
        reason: "the changed error variant is not asserted exactly".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    entry.class = classify_seam(&entry.seam, &entry.evidence);

    let readiness = repair_route_readiness(&entry);
    if readiness.state != RepairRouteState::Ready || !readiness.is_repair_ready() {
        return Err(format!(
            "expected a ready error-variant route: {readiness:?}"
        ));
    }

    let packet: Value = serde_json::from_str(
        &crate::output::agent_seam_packets::render_agent_seam_packet_json(&entry),
    )
    .map_err(|error| format!("parse canonical packet: {error}"))?;
    let packet = &packet["packets"][0];
    if packet["task"] != "write_targeted_test"
        || packet["recommended_test"]["file"] != "tests/pricing_tests.rs"
        || packet["evidence_record"]["canonical_item"]["repair_route"]["repair_kind"]
            != "add_exact_error_variant"
        || !packet["evidence_record"]["canonical_item"]["repair_route"]["suggested_assertion"]
            .as_str()
            .is_some_and(|assertion| assertion.contains("PricingError::Other"))
        || packet["evidence_record"]["recommendation"]["verify_command"].is_null()
        || packet["evidence_record"]["canonical_item"]["receipt_command"].is_null()
    {
        return Err(format!(
            "canonical packet lost the producer route: {packet}"
        ));
    }
    Ok(())
}

/// #4307 acceptance (written non-claim fork): the actionable record's
/// verify display stays Direct over the pilot snapshots the
/// record-producing flow maintains, so record-backed packets keep an
/// executable route for the bounded verify-execute authority and the
/// editor safety filter keeps accepting the payload. A contributor
/// "finishing" the chain with a redirect must fail here first — and would
/// then fail the verify-execute journey (`verification_rejected_policy`).
#[test]
fn actionable_verify_stays_direct_over_producer_maintained_pilot_snapshots() -> Result<(), String> {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);
    let canonical_item = &json["canonical_item"];

    let verify = canonical_item["verify_command"]
        .as_str()
        .ok_or_else(|| "actionable record carries a verify command".to_string())?;
    assert_eq!(verify, VERIFY_COMMAND);

    // Producer-bound inputs: `ripr pilot` writes exactly these snapshot
    // files, so a consumer of this record can resolve them under its root.
    assert!(
        verify.contains("--before target/ripr/pilot/repo-exposure.json")
            && verify.contains("--after target/ripr/pilot/after.repo-exposure.json"),
        "verify inputs must be the pilot snapshots the record flow maintains: {verify}"
    );
    // Written non-claim: no redirect. A redirected display would retype
    // the route shell_required and leave record-backed packets without an
    // executable route for verify-execute, and the editor safety filter
    // refuses the payload outright.
    assert!(
        !verify.contains('>'),
        "the record verify display must stay Direct (no redirect): {verify}"
    );

    let spec = &canonical_item["command_specs"]["verify"];
    assert_eq!(spec["execution_mode"], "direct");
    assert_eq!(
        spec["expected_writes"].as_array().map(Vec::is_empty),
        Some(true),
        "a Direct verify display must not claim writes it does not make"
    );

    // The receipt keeps reading the workflow loop's verify artifact; the
    // accepted family split (advisory pilot verify vs persisted workflow
    // artifact) is the non-claim this test pins, with `ripr agent status`
    // as the recovery route for a missing artifact.
    let receipt = canonical_item["receipt_command"]
        .as_str()
        .ok_or_else(|| "actionable record carries a receipt command".to_string())?;
    assert!(
        receipt.contains(&format!("--verify-json {WORKFLOW_AGENT_VERIFY_ARTIFACT}")),
        "receipt must read the workflow verify artifact: {receipt}"
    );
    Ok(())
}

#[test]
fn readiness_terminal_states_follow_classifier_class() {
    let intentional = sample_classified(StageState::Yes, SeamGripClass::Intentional);
    assert_eq!(
        repair_route_readiness(&intentional).state,
        RepairRouteState::PolicyExcluded
    );

    let suppressed = sample_classified(StageState::Yes, SeamGripClass::Suppressed);
    assert_eq!(
        repair_route_readiness(&suppressed).state,
        RepairRouteState::PolicyExcluded
    );

    let strong = sample_classified(StageState::Yes, SeamGripClass::StronglyGripped);
    assert_eq!(
        repair_route_readiness(&strong).state,
        RepairRouteState::AlreadyGripped
    );
}

#[test]
fn readiness_class_ceiling_preserves_known_facts_for_unknown_grip_classes() {
    for (class, missing_stage) in [
        (
            SeamGripClass::ActivationUnknown,
            "incomplete evidence stage: activation",
        ),
        (
            SeamGripClass::PropagationUnknown,
            "incomplete evidence stage: propagation",
        ),
        (
            SeamGripClass::ObservationUnknown,
            "incomplete evidence stage: observation",
        ),
        (
            SeamGripClass::DiscriminationUnknown,
            "incomplete evidence stage: discrimination",
        ),
        (SeamGripClass::Opaque, "incomplete evidence stage: opaque"),
    ] {
        let mut entry = sample_classified(StageState::Yes, class);
        entry.class = class;
        let readiness = repair_route_readiness(&entry);

        assert_eq!(readiness.state, RepairRouteState::StaticLimitation);
        assert!(matches!(
            readiness.target_selection,
            RepairTargetSelection::Existing(_)
        ));
        assert!(readiness.test_target.is_some());
        assert!(
            readiness
                .present_evidence
                .contains(&"safe test target".to_string())
        );
        assert!(
            readiness
                .present_evidence
                .iter()
                .any(|evidence| evidence.starts_with("producer-owned missing discriminator fact"))
        );
        assert!(
            readiness
                .required_evidence
                .contains(&missing_stage.to_string())
        );
        assert!(
            readiness
                .missing_evidence
                .contains(&missing_stage.to_string())
        );
    }
}

#[test]
fn readiness_class_ceiling_preserves_actionable_and_terminal_mappings() {
    for class in [
        SeamGripClass::WeaklyGripped,
        SeamGripClass::Ungripped,
        SeamGripClass::ReachableUnrevealed,
    ] {
        let mut entry = sample_classified(StageState::Yes, class);
        entry.class = class;
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::Ready
        );
    }

    let strong = sample_classified(StageState::Yes, SeamGripClass::StronglyGripped);
    assert_eq!(
        repair_route_readiness(&strong).state,
        RepairRouteState::AlreadyGripped
    );
    for class in [SeamGripClass::Intentional, SeamGripClass::Suppressed] {
        let entry = sample_classified(StageState::Yes, class);
        assert_eq!(
            repair_route_readiness(&entry).state,
            RepairRouteState::PolicyExcluded
        );
    }
}

/// #3906: the canonical repair card names `agent repair` only for an
/// actionable seam past the fail-closed repair-packet flip. The second
/// entry keeps its seam id but adds a TypeScript observer beside the Rust
/// test, so the flip refuses it (unresolved oracle path) and the item
/// becomes a static limitation: a known seam with a non-actionable route
/// gets no repair start and no verify or receipt command.
#[test]
fn canonical_item_names_the_repair_start_only_past_the_repair_packet_flip() -> Result<(), String> {
    let eligible = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let mut ineligible = eligible.clone();
    let mut observer = ineligible
        .evidence
        .related_tests
        .first()
        .map(|test| test.as_ref().clone())
        .ok_or("fixture must have a related test")?;
    observer.file = std::path::PathBuf::from("tests/pricing.test.ts");
    ineligible
        .evidence
        .related_tests
        .push(std::sync::Arc::new(observer));

    for (entry, want) in [(eligible, true), (ineligible, false)] {
        if repair_packet_eligibility(&entry).eligible() != want {
            return Err(format!("fixture eligibility must be {want}"));
        }
        let json = evidence_record_json_value(&evidence_record_for(&entry, None));
        let item = &json["canonical_item"];
        let expected_state = if want {
            "actionable"
        } else {
            "static_limitation"
        };
        if item["gap_state"] != expected_state {
            return Err(format!(
                "fixture gap_state must be {expected_state}: {item}"
            ));
        }
        let expected = want.then(|| {
            format!(
                "ripr agent repair --root . --seam-id {} --phase before",
                entry.seam.id().as_str()
            )
        });
        if item["repair_command"] != json!(expected) {
            return Err(format!(
                "repair_command {} for eligible={want}",
                item["repair_command"]
            ));
        }
        // Today actionability already refuses what the flip refuses, so
        // the record above cannot tell the two checks apart. Hand the
        // builder an actionable state directly: the flip alone must still
        // withhold the command if actionability ever drifts wider.
        if canonical_repair_command_for(&entry, "actionable", ".").is_some() != want {
            return Err(format!(
                "builder must follow the flip, not gap_state, for eligible={want}"
            ));
        }
    }
    Ok(())
}

/// #22168: a seam id check refuses carries no `canonical_item.repair_command`.
#[test]
fn check_refused_start_withholds_canonical_repair_command() -> Result<(), String> {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    entry.evidence.reach = stage(StageState::No, "no test path");
    let Some(start) = evidence_record_for(&entry, None)
        .canonical_item
        .repair_command
        .clone()
    else {
        return Err("fixture must carry a repair start before the veto".to_string());
    };
    let mut refused = std::collections::BTreeSet::new();
    refused.insert(entry.seam.id().as_str().to_string());
    let gate = crate::output::evidence_record::RepairStartVeto::new(None, Some(&refused));
    let record = evidence_record_for(&entry, None).with_repair_start_gate(&entry, gate);
    if record.canonical_item.repair_command.is_some() {
        return Err(format!("veto must withhold the start (had {start})"));
    }
    if record.canonical_item.gap_state != "actionable" {
        return Err(format!(
            "gap_state must stay actionable, got {}",
            record.canonical_item.gap_state
        ));
    }
    Ok(())
}

/// A seam whose related test lives in an inline `#[cfg(test)]` module of
/// the source file passes the repair-packet flip, but `agent repair`
/// refuses a non-test-surface edit target before it builds a cage. The
/// repair start must not be offered for it; the same seam with its test
/// under `tests/` keeps it (#3906).
#[test]
fn repair_start_requires_a_test_surface_edit_target() -> Result<(), String> {
    let under_tests = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let mut inline = under_tests.clone();
    for test in &mut inline.evidence.related_tests {
        let test = std::sync::Arc::make_mut(test);
        test.file = std::path::PathBuf::from("src/lib.rs");
    }
    // #5210: the related test lives in the seam's own file, whose one
    // governed inline test module the InlineUnit producer admitted. The
    // edit cage can confine a repair to that module, so the start is
    // offered. The same region recorded for a different file, or no
    // region at all (`inline` above), still withholds it.
    let mut own_file_inline = under_tests.clone();
    for test in &mut own_file_inline.evidence.related_tests {
        let test = std::sync::Arc::make_mut(test);
        test.file = std::path::PathBuf::from("src/pricing.rs");
    }
    let region = |file: &str| crate::analysis::new_test_target::NewTestTargetAdmission {
        owner_inline_region: Some(
            crate::analysis::new_test_target::InlineTestRegionAuthority {
                file: std::path::PathBuf::from(file),
                module_name: "tests".to_string(),
                parent_modules: Vec::new(),
                body_start: 0,
                close_brace_start: 0,
                source_digest: String::new(),
            },
        ),
        ..Default::default()
    };
    own_file_inline.evidence.new_test_target = Some(region("src/pricing.rs"));
    let mut other_file_region = own_file_inline.clone();
    other_file_region.evidence.new_test_target = Some(region("src/other.rs"));

    for (entry, want, test_surface) in [
        (under_tests, true, true),
        (inline, false, false),
        (own_file_inline, true, false),
        (other_file_region, false, false),
    ] {
        if !repair_packet_eligibility(&entry).eligible() {
            return Err(format!("fixture must pass the flip (want={want})"));
        }
        let target = recommended_test_for(&entry).file;
        if is_test_surface_path(&target) != test_surface {
            return Err(format!("fixture edit target `{target}` for want={want}"));
        }
        if recommended_test_is_repair_edit_target(&entry) != want {
            return Err(format!("routable edit target `{target}` for want={want}"));
        }
        if repair_start_command_for(&entry, ".").is_some() != want {
            return Err(format!("repair start for edit target `{target}`"));
        }
        let json = evidence_record_json_value(&evidence_record_for(&entry, None));
        if json["canonical_item"]["repair_command"].is_null() == want {
            return Err(format!(
                "canonical_item.repair_command for edit target `{target}`: {}",
                json["canonical_item"]["repair_command"]
            ));
        }
    }
    Ok(())
}

/// #5210 end to end over the production analysis path: the
/// `cargo new --lib` shape (public crate-root owner, weak test in the
/// file's one inline `#[cfg(test)] mod tests`, no `tests/`) is offered a
/// repair start for `src/lib.rs`; a second governed inline module in the
/// same file withdraws it.
#[test]
fn inline_cfg_test_library_offers_a_repair_start_only_with_one_governed_module()
-> Result<(), String> {
    const LIB: &str = "pub fn discount(total: u32) -> u32 {\n    if total >= 100 {\n        total - 10\n    } else {\n        total\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn discount_runs() {\n        let _ = discount(150);\n    }\n}\n";
    let second = format!("{LIB}\n#[cfg(test)]\nmod more_tests {{\n    use super::*;\n}}\n");
    for (label, lib, want) in [("one", LIB.to_string(), true), ("two", second, false)] {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("ripr-5210-{label}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
        let classified = crate::analysis::inventory_classified_seams_at_with_config(
            &root,
            &crate::config::RiprConfig::default(),
        )
        .map(|(classified, _)| classified);
        let _ = std::fs::remove_dir_all(&root);
        let classified = classified?;
        let entry = classified
            .iter()
            .find(|entry| entry.seam.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| format!("{label}: expected the boundary seam"))?;
        if recommended_test_for(entry).file != "src/lib.rs" {
            return Err(format!(
                "{label}: fixture must recommend src/lib.rs, got {}",
                recommended_test_for(entry).file
            ));
        }
        if recommended_test_is_repair_edit_target(entry) != want
            || repair_start_command_for(entry, ".").is_some() != want
        {
            return Err(format!("{label}: repair start offered must be {want}"));
        }
    }
    Ok(())
}

#[test]
fn evidence_record_carries_identity_path_guidance_and_calibration_placeholder() {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let seam_id = entry.seam.id().as_str().to_string();
    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["schema_version"], "0.1");
    assert_eq!(json["seam_id"], seam_id);
    assert!(json["canonical_gap_id"].is_null());
    assert!(json["canonical_gap_group_size"].is_null());
    assert!(json["canonical_gap_reason"].is_null());
    assert_eq!(json["owner"], "pricing::discounted_total");
    assert_eq!(json["location"]["file"], "src/pricing.rs");
    assert_eq!(json["location"]["line"], 88);
    assert_eq!(json["seam_kind"], "predicate_boundary");
    assert_eq!(json["grip_class"], "weakly_gripped");
    assert_eq!(json["headline_eligible"], true);
    assert_eq!(json["raw_findings"][0]["file"], "src/pricing.rs");
    assert_eq!(json["raw_findings"][0]["line"], 88);
    assert_eq!(json["raw_findings"][0]["kind"], "weakly_gripped");
    assert_eq!(
        json["raw_findings"][0]["expression"],
        "amount >= discount_threshold"
    );
    assert_eq!(json["raw_findings"][0]["probe_kind"], "predicate_boundary");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "gap");
    assert_eq!(
        json["canonical_item"]["evidence_class"],
        "predicate_boundary"
    );
    assert_eq!(json["canonical_item"]["gap_state"], "actionable");
    assert_eq!(json["canonical_item"]["actionability"], "upgrade_assertion");
    assert_eq!(
        json["canonical_item"]["primary_anchor"]["file"],
        "src/pricing.rs"
    );
    assert_eq!(json["canonical_item"]["primary_anchor"]["line"], 88);
    assert_eq!(
        json["canonical_item"]["primary_anchor"]["reason"],
        "record_location"
    );
    assert_eq!(
        json["canonical_item"]["raw_spans"][0]["start_line"],
        json["raw_findings"][0]["line"]
    );
    assert_eq!(
        json["canonical_item"]["raw_spans"][0]["end_line"],
        json["raw_findings"][0]["line"]
    );
    assert_eq!(
        json["canonical_item"]["repair_route"]["repair_kind"],
        "add_boundary_assertion"
    );
    assert_eq!(
        json["canonical_item"]["repair_route"]["target_test_type"],
        "boundary_discriminator"
    );
    assert_eq!(
        json["canonical_item"]["repair_route"]["suggested_assertion"],
        "assert_eq!(discounted_total(/* boundary input where amount >= discount_threshold */), /* expected */)"
    );
    assert_eq!(
        json["canonical_item"]["recommended_repair"],
        "Add or strengthen `assert_eq!(discounted_total(/* boundary input where amount >= discount_threshold */), /* expected */)` for `discount_threshold (equality boundary)` in `tests/pricing_tests.rs` as `discounted_total_boundary_test`."
    );
    assert_eq!(
        json["canonical_item"]["related_test"]["name"],
        "below_threshold_has_no_discount"
    );
    assert_eq!(json["canonical_item"]["confidence"]["basis"], "static_only");
    assert_eq!(json["canonical_item"]["verify_command"], VERIFY_COMMAND);
    let expected_receipt_command = agent_receipt_command(
        ".",
        WORKFLOW_AGENT_VERIFY_ARTIFACT,
        &seam_id,
        Some(WORKFLOW_AGENT_RECEIPT_ARTIFACT),
    );
    assert_eq!(
        json["canonical_item"]["receipt_command"],
        expected_receipt_command
    );
    assert!(json["presentation_text"].is_null());
    assert_eq!(json["evidence_path"]["activate"]["state"], "yes");
    assert_eq!(json["observed_values"][0]["context"], "function_argument");
    assert_eq!(
        json["missing_discriminators"][0]["flow_sink"]["kind"],
        "return_value"
    );
    assert_eq!(
        json["related_tests"][0]["name"],
        "below_threshold_has_no_discount"
    );
    assert_eq!(
        json["related_tests"][0]["oracle_semantics"]["observes"],
        "some error occurred"
    );
    assert_eq!(
        json["related_tests"][0]["oracle_semantics"]["missing"],
        "the exact error variant or payload that would discriminate the changed behavior"
    );
    assert_eq!(
        json["related_tests"][0]["oracle_semantics"]["upgrade_suggestion"],
        "add an exact returned-value assertion at the missing boundary value"
    );
    assert_eq!(
        json["recommendation"]["assertion_shape"]["kind"],
        "exact_return_value"
    );
    assert_eq!(
        json["actionability"]["class"],
        "actionable_assertion_upgrade"
    );
    assert_eq!(json["calibration"]["agreement"], "no_runtime_data");
    assert_eq!(json["static_limitations"].as_array().map(Vec::len), Some(0));
}

/// The default family is the editor pilot family (pinned above); a
/// producer whose document writes its own snapshots replaces the family
/// in every verify projection at once — `recommendation.verify_command`,
/// `canonical_item.verify_command`, and the typed
/// `command_specs.verify` — so the three cannot disagree (#4379).
#[test]
fn verify_command_family_flows_into_every_verify_projection() {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let workflow = workflow_snapshot_verify_command();
    let json = evidence_record_json_value(&evidence_record_with_verify_command(
        &entry,
        None,
        Some(&workflow),
    ));

    assert_eq!(
        json["recommendation"]["verify_command"], workflow,
        "recommendation must carry the passed family"
    );
    assert_eq!(
        json["canonical_item"]["verify_command"], workflow,
        "canonical item must carry the passed family"
    );
    let spec = &json["canonical_item"]["command_specs"]["verify"];
    assert_eq!(
        spec["human_display"], workflow,
        "command spec must carry the same published display"
    );
    assert_eq!(
        spec["args"],
        json!([
            "agent",
            "verify",
            "--root",
            ".",
            "--before",
            "target/ripr/workflow/before.repo-exposure.json",
            "--after",
            "target/ripr/workflow/after.repo-exposure.json",
            "--json"
        ])
    );
    assert_eq!(spec["role"], "verify");
    assert_eq!(spec["execution_mode"], "direct");

    // Change exactly one snapshot argument. The same public text fields
    // still carry the supplied display, without publishing typed argv.
    let changed = "ripr agent verify --root . --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/other.repo-exposure.json --json";
    let alternate = evidence_record_json_value(&evidence_record_with_verify_command(
        &entry,
        None,
        Some(changed),
    ));
    assert_eq!(alternate["recommendation"]["verify_command"], changed);
    assert_eq!(alternate["canonical_item"]["verify_command"], changed);
    assert_eq!(
        alternate["canonical_item"]["command_specs"]["verify"],
        Value::Null
    );
}

/// #3948: a standalone root with shell punctuation renders a quoted,
/// pasteable verify display that display recovery refuses; the producer's
/// own display still carries its typed spec with the portable argv, and a
/// display naming another root does not.
#[test]
fn bound_verify_keeps_its_typed_spec_for_punctuated_roots() -> Result<(), String> {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    for root in ["/tmp/design & tests", "/tmp/cost$center/repo"] {
        let display = workflow_snapshot_verify_command_for(root);
        let json = evidence_record_json_value(&evidence_record_with_bound_verify_command(
            &entry,
            None,
            Some(&display),
            std::path::Path::new(root),
        ));
        let spec = &json["canonical_item"]["command_specs"]["verify"];
        if spec["human_display"] != display.as_str() {
            return Err(format!("{root}: verify spec lost its display: {spec}"));
        }
        let args: Vec<&str> = spec["args"]
            .as_array()
            .ok_or_else(|| format!("{root}: verify spec has no args: {spec}"))?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if !args.windows(2).any(|pair| pair == ["--root", "."]) {
            return Err(format!("{root}: concrete root entered argv: {args:?}"));
        }

        let elsewhere = evidence_record_json_value(&evidence_record_with_bound_verify_command(
            &entry,
            None,
            Some(&display),
            std::path::Path::new("/tmp/other checkout"),
        ));
        if elsewhere["canonical_item"]["command_specs"]["verify"] != Value::Null {
            return Err(format!(
                "{root}: a display bound to another root gained a typed spec"
            ));
        }
    }
    Ok(())
}

/// A seam without concrete guidance keeps its verify projections null in
/// every family: binding a snapshot family must not manufacture an
/// actionable verify step (fail-closed, #4379).
#[test]
fn verify_command_family_override_stays_fail_closed_for_static_limitations() {
    let limited = sample_cross_language_classified(
        SeamGripClass::WeaklyGripped,
        vec![external_typescript_related_test()],
    );
    let json = evidence_record_json_value(&evidence_record_with_verify_command(
        &limited,
        None,
        Some(&workflow_snapshot_verify_command()),
    ));

    assert_eq!(json["recommendation"]["verify_command"], Value::Null);
    assert_eq!(json["canonical_item"]["verify_command"], Value::Null);
}

/// A producer whose document advertises no independent verify route
/// (the prepared repair packet: its after phase verifies against the
/// attempt's retained before snapshot) passes [`None`]; an actionable
/// record must still keep every verify projection null, so following the
/// typed spec can never verify against a snapshot family the document
/// does not bind to this attempt (fail-closed, #4379).
#[test]
fn verify_command_none_keeps_every_verify_projection_null_for_actionable_records() {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let json = evidence_record_json_value(&evidence_record_with_verify_command(&entry, None, None));

    assert_eq!(
        json["actionability"]["has_concrete_guidance"],
        Value::Bool(true)
    );
    assert_eq!(json["recommendation"]["verify_command"], Value::Null);
    assert_eq!(json["canonical_item"]["verify_command"], Value::Null);
    assert_eq!(
        json["canonical_item"]["command_specs"]["verify"]["human_display"],
        Value::Null
    );
}

#[test]
fn evidence_record_routes_ts_tested_rust_binding_seam_to_cross_language_limitation() {
    let entry = sample_cross_language_classified(
        SeamGripClass::WeaklyGripped,
        vec![external_typescript_related_test()],
    );
    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["actionability"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["verify_command"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(json["raw_findings"][0]["file"], "src/jsc/Blob.rs");
    assert_eq!(json["raw_findings"][0]["line"], 88);
    assert_eq!(
        json["static_limitations"][0]["category"],
        CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE
    );
    assert_eq!(
        json["static_limitations"][1]["category"],
        CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY
    );
    assert_eq!(
        json["static_limitations"][1]["repair_route"],
        CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["category"],
        CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][1]["category"],
        CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY
    );
    assert!(
        json["canonical_item"]["recommended_repair"]
            .as_str()
            .is_some_and(|text| text.contains(CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE))
    );
    assert_eq!(
        json["related_tests"][0]["file"],
        "test/js/web/fetch/blob.test.ts"
    );
}

#[test]
fn evidence_record_routes_external_language_related_tests_to_oracle_visibility_limitation() {
    for (file, summary) in [
        (
            "test/js/web/fetch/blob.test.ts",
            "TypeScript exact value oracle",
        ),
        (
            "test/js/web/fetch/blob.test.js",
            "JavaScript exact value oracle",
        ),
        (
            "tests/integration/test_blob.py",
            "Python exact value oracle",
        ),
    ] {
        let entry = sample_cross_language_classified(
            SeamGripClass::WeaklyGripped,
            vec![external_language_related_test(file, summary)],
        );
        let record = evidence_record_for(&entry, None);
        let json = evidence_record_json_value(&record);

        assert_eq!(json["actionability"]["class"], "static_limitation");
        assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
        assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
        assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
        assert_eq!(json["canonical_item"]["verify_command"], Value::Null);
        assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
        assert_eq!(
            json["static_limitations"][0]["category"],
            CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY
        );
        assert_eq!(
            json["static_limitations"][0]["repair_route"],
            CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE
        );
        assert_eq!(json["related_tests"][0]["file"], file);
    }
}

#[test]
fn evidence_record_routes_binding_seam_without_rust_test_context_to_target_limitation() {
    let entry = sample_cross_language_classified(SeamGripClass::Ungripped, Vec::new());
    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(
        json["static_limitations"][0]["category"],
        CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE
    );
    assert_eq!(
        json["static_limitations"][1]["category"],
        CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY
    );
    assert_eq!(
        json["static_limitations"][1]["repair_route"],
        CROSS_LANGUAGE_TARGET_UNRESOLVED_REPAIR_ROUTE
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][1]["category"],
        CROSS_LANGUAGE_TARGET_UNRESOLVED_CATEGORY
    );
}

#[test]
fn evidence_record_routes_binding_and_ffi_surface_hints_to_oracle_visibility_limitation() {
    for (file, owner, expression) in [
        (
            "src/ffi/blob.rs",
            "Blob::from_native",
            "extern \"C\" blob_shared_or_resizable",
        ),
        (
            "src/bindings/blob.rs",
            "Blob::from_js_without_defer_gc",
            "array_buffer.shared || array_buffer.resizable",
        ),
    ] {
        let entry = sample_cross_language_surface_classified(
            file,
            owner,
            expression,
            SeamGripClass::WeaklyGripped,
            Vec::new(),
        );
        let record = evidence_record_for(&entry, None);
        let json = evidence_record_json_value(&record);

        assert_eq!(json["actionability"]["class"], "static_limitation");
        assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
        assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
        assert_eq!(
            json["static_limitations"][0]["category"],
            CROSS_LANGUAGE_ORACLE_VISIBILITY_CATEGORY
        );
        assert_eq!(
            json["static_limitations"][0]["repair_route"],
            CROSS_LANGUAGE_ORACLE_VISIBILITY_REPAIR_ROUTE
        );
    }
}

#[test]
fn typed_activation_survives_absent_reach_even_with_legacy_absence_wording() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.reach.state = StageState::No;
    entry.evidence.activate.summary = "No concrete activation values observed for seam `x`".into();
    for (kind, expected) in [
        (None, None),
        (
            Some(StaticLimitKind::ActivationBoundaryInputUnresolved),
            Some("activation_boundary_input_unresolved"),
        ),
    ] {
        entry.evidence.activate.static_limit_kind = kind;
        let rows = static_limitations_for(&entry);
        let categories: Vec<_> = rows
            .iter()
            .filter(|row| row.stage == "activate")
            .map(|row| row.category.as_str())
            .collect();
        assert_eq!(categories, expected.into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn typed_stage_aliases_keep_the_stage_wire_values() {
    use StaticLimitKind as K;
    for (stage, kind, expected) in [
        (
            "reach",
            K::RustMacroReachUnresolved,
            "opaque_static_evidence",
        ),
        (
            "reach",
            K::RustMacroWrappedTestCallUnresolved,
            "opaque_static_evidence",
        ),
        ("activate", K::MockedModule, "unsupported_mock_shape"),
        ("activate", K::Metaprogramming, "macro_generated_value"),
        (
            "discriminate",
            K::OpaqueCustomAssertionHelper,
            "opaque_helper_call",
        ),
        ("reach", K::DynamicDispatch, "dynamic_dispatch"),
        (
            "activate",
            K::RustMacroReachUnresolved,
            K::RustMacroReachUnresolved.as_str(),
        ),
    ] {
        assert_eq!(
            StageLimitationCategory::from_kind(stage, kind).as_str(),
            expected
        );
    }
}

#[test]
fn typed_stage_category_survives_summary_changes_and_legacy_stages_keep_their_category() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    for (kind, summary, expected) in [
        (
            Some(StaticLimitKind::RustCallFactBudget),
            "unresolved",
            "rust_call_fact_budget",
        ),
        (
            Some(StaticLimitKind::RustCallFactBudget),
            "mock snapshot",
            "rust_call_fact_budget",
        ),
        (
            Some(StaticLimitKind::ActivationBoundaryInputUnresolved),
            "mock snapshot",
            "activation_boundary_input_unresolved",
        ),
        (None, "mock snapshot", "unsupported_mock_shape"),
    ] {
        entry.evidence.activate.static_limit_kind = kind;
        entry.evidence.activate.summary = summary.to_string();
        let mut rows = Vec::new();
        push_stage_limitation(&mut rows, "activate", &entry.evidence.activate, &entry);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].category, expected);
        assert_eq!(rows[0].reason, summary);
    }
}

#[test]
fn evidence_record_names_static_limitations_from_unknown_stages() {
    let record = evidence_record_for(
        &sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown),
        None,
    );
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["actionability"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["category"],
        "activation_static_unknown"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/static-limitation-taxonomy"
    );
    assert_eq!(
        json["canonical_item"]["recommended_repair"],
        "Inspect static limitation `activation_static_unknown` via `analysis/static-limitation-taxonomy`."
    );
    assert_eq!(
        json["recommendation"]["action"],
        "inspect_static_limitation"
    );
    assert_eq!(json["recommendation"]["verify_command"], Value::Null);
    assert_eq!(json["static_limitations"][0]["stage"], "activate");
    assert_eq!(json["static_limitations"][0]["state"], "unknown");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_static_unknown"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/static-limitation-taxonomy"
    );
}

#[test]
fn a_test_pinning_a_different_arm_is_not_offered_to_imitate() {
    // #12734: an exact error-variant assertion that cannot see this seam's
    // returned value shows the reader nothing to imitate for the seam.
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let template = (*entry.evidence.related_tests[0]).clone();
    let mut other_arm = template.clone();
    other_arm.test_name = "pins_the_err_arm".to_string();
    other_arm.oracle_kind = crate::domain::OracleKind::ExactErrorVariant;
    other_arm.oracle_strength = crate::domain::OracleStrength::None;
    let mut weak = template;
    weak.test_name = "reads_the_value_loosely".to_string();
    weak.oracle_kind = crate::domain::OracleKind::RelationalCheck;
    weak.oracle_strength = crate::domain::OracleStrength::Weak;

    entry.evidence.related_tests = vec![
        std::sync::Arc::new(other_arm.clone()),
        std::sync::Arc::new(weak),
    ];
    let record = evidence_record_for(&entry, None);
    assert_eq!(
        record
            .recommendation
            .nearest_test_to_imitate
            .as_ref()
            .map(|test| test.name.as_str()),
        Some("reads_the_value_loosely"),
        "the different-arm pin is skipped for the next related test"
    );

    entry.evidence.related_tests = vec![std::sync::Arc::new(other_arm)];
    let record = evidence_record_for(&entry, None);
    assert!(
        record.recommendation.nearest_test_to_imitate.is_none(),
        "a lone different-arm pin is not offered: {:?}",
        record.recommendation.nearest_test_to_imitate
    );
}

#[test]
fn evidence_record_carries_recommended_test_as_canonical_related_target() {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    entry.evidence.related_tests.clear();

    let record = evidence_record_for(&entry, None);

    assert_eq!(record.actionability.class, "static_limitation");
    assert!(record.recommendation.nearest_test_to_imitate.is_none());
    assert!(matches!(
        repair_route_readiness(&entry).target_selection,
        RepairTargetSelection::Missing
    ));

    let recommended_test = record.recommendation.recommended_test.as_ref();
    let related_test = record.canonical_item.related_test.as_ref();

    assert!(recommended_test.is_none());
    assert!(related_test.is_none());
}

#[test]
fn evidence_record_keeps_unresolved_boundary_operands_as_named_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "activation_boundary_input_unresolved: Boundary activation operand is iterator-derived for seam `idx >= offset`; add analyzer support for iterator boundary operand resolution before emitting an actionable repair packet",
    );
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(json["observed_values"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        json["missing_discriminators"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["category"],
        "activation_boundary_input_unresolved"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/iterator-boundary-operand-resolution"
    );
    assert!(
        !json["canonical_item"]["recommended_repair"]
            .as_str()
            .unwrap_or_default()
            .contains("Add or strengthen")
    );
}

#[test]
fn evidence_record_routes_computed_boundary_operands_to_local_computed_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "activation_boundary_input_unresolved: Boundary activation operands are local or computed for seam `amount >= threshold`; add analyzer support for local/computed boundary operand resolution before emitting an actionable repair packet",
    );
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(json["observed_values"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        json["missing_discriminators"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["category"],
        "activation_boundary_input_unresolved"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/local-computed-boundary-operand-resolution"
    );
    assert!(
        !json["canonical_item"]["recommended_repair"]
            .as_str()
            .unwrap_or_default()
            .contains("Add or strengthen")
    );
}

#[test]
fn evidence_record_routes_member_boundary_operands_to_local_member_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.seam = RepoSeam::new(
        "src/activation.rs",
        "activation::owner_call_parameter_values",
        SeamKind::PredicateBoundary,
        58,
        58,
        "call.name != owner_name",
        RequiredDiscriminator::BoundaryValue {
            description: "call.name != owner_name".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.activate = stage(
        StageState::Unknown,
        "activation_boundary_input_unresolved: Boundary activation operands are local, member-access, or computed for seam `call.name != owner_name`; add analyzer support for member boundary operand resolution before emitting an actionable repair packet",
    );
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["category"],
        "activation_boundary_input_unresolved"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/local-member-boundary-operand-resolution"
    );
}

#[test]
fn evidence_record_routes_closure_boundary_operands_to_closure_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "activation_boundary_input_unresolved: Boundary activation operand is closure-derived for seam `function.id == owner`; add analyzer support for closure boundary operand resolution before emitting an actionable repair packet",
    );
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(json["observed_values"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        json["missing_discriminators"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["category"],
        "activation_boundary_input_unresolved"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/closure-boundary-operand-resolution"
    );
    assert!(
        !json["canonical_item"]["recommended_repair"]
            .as_str()
            .unwrap_or_default()
            .contains("Add or strengthen")
    );
}

#[test]
fn member_boundary_operand_route_requires_identifier_member_tokens() {
    for token in [
        "call.name",
        "left_value.value",
        "!owner.name",
        "(row.field)",
    ] {
        assert!(
            token_has_member_access(token),
            "member operand token should match: {token}"
        );
    }

    for token in [
        "1.0",
        "call.name()",
        "owner_name",
        ".field",
        "owner.",
        "owner.name.",
        "(row.field",
        "row.field)",
        "((row.field))",
        "row.my-field",
    ] {
        assert!(
            !token_has_member_access(token),
            "non-member operand token should not match: {token}"
        );
    }
}

#[test]
fn evidence_record_splits_same_file_only_owner_call_absence_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `return false`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::SameTestFile;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Medium;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(json["recommendation"]["verify_command"], Value::Null);
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_same_file_only"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/same-file-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/same-file-owner-call-tracing"
    );
}

#[test]
fn evidence_record_routes_same_file_receiver_method_owner_call_absence_limitation() {
    let mut entry = sample_call_presence_classified();
    entry.seam = RepoSeam::new(
        "src/canonical_gap.rs",
        "canonical_gap::required_discriminator_text",
        SeamKind::CallPresence,
        101,
        101,
        "description.clone()",
        RequiredDiscriminator::CallSite {
            target: "description.clone()".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `description.clone()`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::SameTestFile;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Medium;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_same_file_only"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/same-file-receiver-method-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/same-file-receiver-method-owner-call-tracing"
    );
}

#[test]
fn evidence_record_keeps_same_file_dotted_non_call_owner_absence_on_generic_route() {
    let mut entry = sample_call_presence_classified();
    entry.seam = RepoSeam::new(
        "src/canonical_gap.rs",
        "canonical_gap::required_discriminator_text",
        SeamKind::CallPresence,
        101,
        101,
        "description.value",
        RequiredDiscriminator::CallSite {
            target: "description.value".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `description.value`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::SameTestFile;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Medium;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_same_file_only"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/same-file-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/same-file-owner-call-tracing"
    );
}

#[test]
fn evidence_record_routes_same_file_primary_owner_call_absence_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `return false`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::SameTestFile;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Medium;
    entry
        .evidence
        .related_tests
        .push(std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "pricing_module_smoke".to_string(),
            file: PathBuf::from("tests/pricing/integration.rs"),
            line: 44,
            test_target: Some(test_target_fixture(
                "pricing_module_smoke",
                "tests/pricing/integration.rs",
                44,
            )),
            oracle_kind: OracleKind::BroadError,
            oracle_strength: OracleStrength::Weak,
            evidence_summary: "module proximity".to_string(),
            relation_reason: RelationReason::SameModule,
            relation_confidence: RelationConfidence::Medium,
        }));
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_same_file_only"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/same-file-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/same-file-owner-call-tracing"
    );
}

#[test]
fn evidence_record_routes_assertion_target_return_value_owner_call_absence_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.seam = RepoSeam::new(
        "src/activation.rs",
        "activation::body_contains_wrapped_local_alias",
        SeamKind::ReturnValue,
        431,
        431,
        "return Some(parameter.clone())",
        RequiredDiscriminator::ReturnValue {
            description: "return Some(parameter.clone())".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `return Some(parameter.clone())`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::AssertionTargetAffinity;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Medium;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_assertion_target_affinity"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/assertion-target-return-value-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/assertion-target-return-value-owner-call-tracing"
    );
}

#[test]
fn evidence_record_splits_assertion_target_owner_call_absence_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `return false`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::AssertionTargetAffinity;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Medium;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_assertion_target_affinity"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/assertion-target-affinity-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/assertion-target-affinity-owner-call-tracing"
    );
}

#[test]
fn evidence_record_splits_call_presence_target_affinity_owner_call_absence_limitation() {
    let record = evidence_record_for(&sample_call_presence_classified(), None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["canonical_item"]["canonical_item_kind"], "limitation");
    assert_eq!(json["canonical_item"]["gap_state"], "static_limitation");
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
    assert_eq!(json["canonical_item"]["receipt_command"], Value::Null);
    assert_eq!(json["recommendation"]["verify_command"], Value::Null);
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_call_presence_target_affinity"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/call-presence-target-affinity-owner-call-tracing"
    );
    assert_eq!(
        json["canonical_item"]["static_limitations"][0]["repair_route"],
        "analysis/call-presence-target-affinity-owner-call-tracing"
    );
}

#[test]
fn evidence_record_keeps_generic_affinity_owner_call_absence_limitation() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `return false`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::FixtureOwnerAffinity;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::Low;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent_affinity_only"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/related-test-affinity-owner-call-tracing"
    );
}

#[test]
fn evidence_record_keeps_owner_call_absence_triage_route_when_owner_call_relation_exists() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(
        StageState::Unknown,
        "No direct owner call observed for value-insensitive seam `return false`",
    );
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_reason =
        RelationReason::DirectOwnerCall;
    std::sync::Arc::make_mut(&mut entry.evidence.related_tests[0]).relation_confidence =
        RelationConfidence::High;
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();

    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "activation_owner_call_absent"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/owner-call-absence-triage"
    );
    assert_eq!(json["canonical_item"]["repair_route"], Value::Null);
}

#[test]
fn evidence_record_marks_opaque_seams_as_static_limitation_work() {
    let record = evidence_record_for(
        &sample_classified(StageState::Opaque, SeamGripClass::Opaque),
        None,
    );
    let json = evidence_record_json_value(&record);

    assert_eq!(json["actionability"]["class"], "static_limitation");
    assert_eq!(json["static_limitations"][0]["stage"], "activate");
    assert_eq!(json["static_limitations"][1]["stage"], "classification");
    assert_eq!(
        json["static_limitations"][1]["category"],
        "opaque_static_evidence"
    );
    assert_eq!(
        json["static_limitations"][1]["repair_route"],
        "analysis/static-limitation-taxonomy"
    );
}

/// RIPR-SPEC-0236 example 23 producer shape: a test calls `run`, whose
/// body reaches a same-crate `macro_rules!` that names private `tier`.
const EXAMPLE_23_MACRO_WITNESS_SUMMARY: &str = "Reach unresolved (rust_macro_reach_unresolved): `calls_run` (tests/run.rs:2) calls `run`, which reaches macro `tier_of!` (src/lib.rs:4) that names `tier`; ripr does not expand macros, so no gap is reported";

fn example_23_macro_witness_classified(reach_summary: &str) -> ClassifiedSeam {
    let mut entry = sample_classified(StageState::Yes, SeamGripClass::Opaque);
    entry.evidence.related_tests.clear();
    entry.evidence.reach = stage(StageState::Opaque, reach_summary);
    entry.evidence.activate = stage(StageState::Yes, "activation not under test");
    entry.evidence.propagate = stage(StageState::Yes, "propagation not under test");
    entry.evidence.observe = stage(StageState::Yes, "observation not under test");
    entry.evidence.discriminate = stage(StageState::Yes, "discrimination not under test");
    entry.evidence.observed_values.clear();
    entry.evidence.missing_discriminators.clear();
    entry
}

fn reach_limitation(json: &Value) -> Option<&Value> {
    json["static_limitations"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["stage"] == "reach"))
}

fn limitation_categories(json: &Value) -> Vec<&str> {
    json["static_limitations"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["category"].as_str())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn evidence_record_maps_example_23_macro_witness_reach_to_opaque_static_evidence() {
    let entry = example_23_macro_witness_classified(EXAMPLE_23_MACRO_WITNESS_SUMMARY);
    let record = evidence_record_for(&entry, None);
    let json = evidence_record_json_value(&record);
    let reach = reach_limitation(&json);
    assert!(
        reach.is_some(),
        "missing reach-stage limitation in {:?}",
        json["static_limitations"]
    );

    assert_eq!(
        reach.and_then(|item| item["state"].as_str()),
        Some("opaque")
    );
    assert!(
        reach
            .and_then(|item| item["reason"].as_str())
            .is_some_and(|reason| {
                reason.contains(StaticLimitKind::RustMacroReachUnresolved.as_str())
            }),
        "expected the producer rust_macro_reach_unresolved token, got {:?}",
        reach.and_then(|item| item["reason"].as_str())
    );
    assert_eq!(
        reach.and_then(|item| item["category"].as_str()),
        Some("opaque_static_evidence")
    );
    assert_eq!(
        reach.and_then(|item| item["repair_route"].as_str()),
        Some("analysis/static-limitation-taxonomy")
    );
    assert!(
        !limitation_categories(&json).contains(&"macro_generated_value"),
        "example 23 must not keep macro_generated_value beside opaque_static_evidence: {:?}",
        limitation_categories(&json)
    );
}

#[test]
fn evidence_record_maps_wrapped_test_call_macro_witness_reach_to_opaque_static_evidence() {
    let summary = "Reach unresolved (rust_macro_wrapped_test_call_unresolved): `calls_run` (tests/run.rs:2) calls `run`, which reaches macro `tier_of!` (src/lib.rs:4) that names `tier`; ripr does not expand macros, so no gap is reported";
    let json = evidence_record_json_value(&evidence_record_for(
        &example_23_macro_witness_classified(summary),
        None,
    ));

    assert_eq!(
        reach_limitation(&json).and_then(|item| item["category"].as_str()),
        Some("opaque_static_evidence")
    );
    assert!(
        !limitation_categories(&json).contains(&"macro_generated_value"),
        "{:?}",
        limitation_categories(&json)
    );
}

#[test]
fn evidence_record_keeps_example_23_opaque_when_test_or_entry_names_look_like_21_or_22() {
    // Same macro-witness token, coincidental snapshot/mock/generated names.
    // Those names own examples 21/22 only when the rust-macro-reach token
    // is absent. Absorbing them here would be a different claim.
    let summary = "Reach unresolved (rust_macro_reach_unresolved): `snapshot_checkout` (tests/mock_checkout.rs:2) calls `generated_route`, which reaches macro `tier_of!` (src/lib.rs:4) that names `tier`; ripr does not expand macros, so no gap is reported";
    let json = evidence_record_json_value(&evidence_record_for(
        &example_23_macro_witness_classified(summary),
        None,
    ));

    assert_eq!(
        reach_limitation(&json).and_then(|item| item["category"].as_str()),
        Some("opaque_static_evidence")
    );
    assert!(
        !limitation_categories(&json).contains(&"macro_generated_value"),
        "{:?}",
        limitation_categories(&json)
    );
    assert!(
        !limitation_categories(&json).contains(&"snapshot_field_unknown"),
        "{:?}",
        limitation_categories(&json)
    );
    assert!(
        !limitation_categories(&json).contains(&"unsupported_mock_shape"),
        "{:?}",
        limitation_categories(&json)
    );
}

#[test]
fn evidence_record_renders_withheld_property_provider_failure_as_static_limitation() {
    // The evidence shape `withhold_unverified_property_provider` produces
    // for a failed offline provider probe (#10864): opaque reach with the
    // provider diagnosis and recovery step, every later stage unknown.
    let summary = "Reach unresolved (rust_macro_reach_unresolved): property macro `proptest!` at tests/props.rs:3 lexically mentions `discounted_total`; offline provider verification; Offline Cargo metadata exited unsuccessfully (status 101). From the same analysis root and environment, run `cargo metadata --offline --locked --format-version 1 --manifest-path Cargo.toml` to inspect Cargo's own diagnostic. Check the installed Cargo/toolchain and locked local inputs, then rerun RIPR after addressing the reported problem. RIPR did not fetch dependencies, install a toolchain or retry online. No generated test, observed value, owner execution or missing-test certainty is established.";
    let mut entry = example_23_macro_witness_classified(summary);
    for stage_evidence in [
        &mut entry.evidence.activate,
        &mut entry.evidence.propagate,
        &mut entry.evidence.observe,
        &mut entry.evidence.discriminate,
    ] {
        *stage_evidence = stage(StageState::Unknown, "provider verification failed");
    }
    entry.evidence.new_test_target = None;
    entry.class = crate::analysis::classify_seam(&entry.seam, &entry.evidence);

    let record = evidence_record_for(&entry, None);
    assert_eq!(record.actionability.class, "static_limitation");
    assert!(!record.actionability.has_concrete_guidance);
    assert!(
        record
            .static_limitations
            .iter()
            .any(|limit| limit.reason.contains("same analysis root and environment")),
        "{:?}",
        record.static_limitations
    );
}

#[test]
fn evidence_record_keeps_macro_generated_value_for_actual_macro_value_limitations() {
    let mut entry = sample_classified(StageState::Unknown, SeamGripClass::ActivationUnknown);
    entry.evidence.activate = stage(StageState::Unknown, "macro generated value hides literal");
    let json = evidence_record_json_value(&evidence_record_for(&entry, None));

    assert_eq!(json["static_limitations"][0]["stage"], "activate");
    assert_eq!(
        json["static_limitations"][0]["category"],
        "macro_generated_value"
    );
    assert_eq!(
        json["static_limitations"][0]["repair_route"],
        "analysis/macro-generated-value-fixtures"
    );
}

#[test]
fn evidence_record_does_not_absorb_example_21_snapshot_name_inference() {
    let summary = "Reach unresolved (rust_integration_public_api_path_unresolved): `snapshot_checkout` (tests/checkout.rs:2) calls `checkout`, which may lead to `tier` through a call path ripr does not fully trace; no gap is reported";
    let json = evidence_record_json_value(&evidence_record_for(
        &example_23_macro_witness_classified(summary),
        None,
    ));

    assert_eq!(
        reach_limitation(&json).and_then(|item| item["category"].as_str()),
        Some("snapshot_field_unknown"),
        "example 21 remains a separate substring misfire"
    );
}

#[test]
fn evidence_record_does_not_absorb_example_22_mock_or_generated_name_inference() {
    let mock_summary = "Reach unresolved (rust_integration_public_api_path_unresolved): `mock_checkout` (tests/checkout.rs:2) calls `checkout`, which may lead to `tier` through a call path ripr does not fully trace; no gap is reported";
    let generated_summary = "Reach unresolved (rust_integration_public_api_path_unresolved): `checks_out` (tests/checkout.rs:2) calls `generated_route`, which may lead to `tier` through a call path ripr does not fully trace; no gap is reported";

    assert_eq!(
        reach_limitation(&evidence_record_json_value(&evidence_record_for(
            &example_23_macro_witness_classified(mock_summary),
            None,
        )))
        .and_then(|item| item["category"].as_str()),
        Some("unsupported_mock_shape"),
        "example 22 mock-name inference stays out of this lane"
    );
    assert_eq!(
        reach_limitation(&evidence_record_json_value(&evidence_record_for(
            &example_23_macro_witness_classified(generated_summary),
            None,
        )))
        .and_then(|item| item["category"].as_str()),
        Some("macro_generated_value"),
        "example 22 generated-entry inference stays out of this lane"
    );
}

#[test]
fn evidence_record_maps_a_producer_typed_reach_limit_to_opaque_static_evidence() {
    // RIPR-SPEC-0236 examples 21 and 22 as the reach producer emits them
    // (#5492): the producer-owned limit decides the category, so a test,
    // entry or type name quoted in the summary cannot. The two tests above
    // keep the untyped summaries on the substring classifier.
    for (summary, limit) in [
        (
            "Reach unresolved (rust_integration_public_api_path_unresolved): `snapshot_checkout` (tests/checkout.rs:2) calls `checkout`, which may lead to `tier` through a call path ripr does not fully trace; no gap is reported",
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
        ),
        (
            "Reach unresolved (rust_integration_public_api_path_unresolved): `mock_checkout` (tests/checkout.rs:2) calls `checkout`, which may lead to `tier` through a call path ripr does not fully trace; no gap is reported",
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
        ),
        (
            "Reach unresolved (rust_transitive_reach_unresolved): `checks_out` (src/lib.rs:9) calls `generated_route`, which may lead to `tier` through a call path ripr does not fully trace; no gap is reported",
            StaticLimitKind::RustTransitiveReachUnresolved,
        ),
        (
            "Reach unresolved (rust_trait_dispatch_unresolved): `fmt` is a trait method of `MockSnapshot`, which operators, formatting and generic calls run without naming it; test `renders` (tests/render.rs:2) uses `MockSnapshot`. ripr does not trace trait dispatch, so no gap is reported",
            StaticLimitKind::RustTraitDispatchUnresolved,
        ),
    ] {
        let mut entry = example_23_macro_witness_classified(summary);
        entry.evidence.unresolved_reach_limit = Some(limit);
        let json = evidence_record_json_value(&evidence_record_for(&entry, None));

        assert_eq!(
            reach_limitation(&json).and_then(|item| item["category"].as_str()),
            Some("opaque_static_evidence"),
            "{summary}"
        );
        assert_eq!(
            reach_limitation(&json).and_then(|item| item["repair_route"].as_str()),
            Some("analysis/static-limitation-taxonomy"),
            "{summary}"
        );
    }
}

#[test]
fn rust_macro_reach_limitation_reason_requires_the_typed_limit_kind_token() {
    assert!(rust_macro_reach_limitation_reason(
        EXAMPLE_23_MACRO_WITNESS_SUMMARY
    ));
    assert!(rust_macro_reach_limitation_reason(
        "Reach unresolved (rust_macro_wrapped_test_call_unresolved): test body"
    ));
    assert!(
        !rust_macro_reach_limitation_reason(
            "Reach unresolved (rust_macro_wrapped_assertion_unresolved): assert_eq! wrapper"
        ),
        "assertion-macro limits are not example 23 reach witnesses"
    );
    assert!(!rust_macro_reach_limitation_reason(
        "macro generated value hides literal"
    ));
    assert!(!rust_macro_reach_limitation_reason(
        "Reach unresolved (rust_integration_public_api_path_unresolved): `snapshot_checkout` calls `generated_route`"
    ));
}

#[test]
fn untyped_stage_limitations_do_not_shadow_typed_kinds() {
    // #14965: an untyped renderer category must not reuse a typed
    // `StaticLimitKind` token; a token the enum owns is emitted through
    // `StageLimitationCategory::Typed`, never as a second literal.
    let typed: std::collections::HashSet<_> = StaticLimitKind::ALL
        .iter()
        .map(|kind| kind.as_str())
        .collect();
    let mut untyped = std::collections::HashSet::new();
    for category in UntypedStageLimitation::ALL.iter().copied() {
        let token = category.as_str();
        assert!(
            !typed.contains(token),
            "{category:?} shadows the typed StaticLimitKind token `{token}`"
        );
        assert!(untyped.insert(token), "duplicate untyped token `{token}`");
    }
    // Negative control: the typed arm the classifier takes for dispatch
    // prose renders the enum's own token.
    assert_eq!(
        legacy_static_limitation_category("reach", "unknown", "dynamic dispatch hides the callee"),
        StageLimitationCategory::Typed(StaticLimitKind::DynamicDispatch)
    );
    assert!(typed.contains("dynamic_dispatch"));
}

#[test]
fn untyped_stage_limitation_wire_tokens_are_pinned() {
    // The evidence-audit maps and fixture corpora key on these strings;
    // renaming one is a wire change, not a refactor.
    let tokens: Vec<&str> = UntypedStageLimitation::ALL
        .iter()
        .map(|category| category.as_str())
        .collect();
    assert_eq!(
        tokens,
        [
            "constructor_field_owner_ambiguous",
            "field_assignment_value_unresolved",
            "cross_file_constant_unresolved",
            "macro_generated_value",
            "opaque_helper_call",
            "unsupported_mock_shape",
            "snapshot_field_unknown",
            "side_effect_sink_unknown",
            "activation_owner_call_absent",
            "activation_owner_call_absent_call_presence_target_affinity",
            "activation_owner_call_absent_assertion_target_affinity",
            "activation_owner_call_absent_affinity_only",
            "activation_owner_call_absent_same_file_only",
            "activation_owner_call_unresolved",
            "activation_value_unresolved",
            "opaque_static_evidence",
            "reachability_static_unknown",
            "activation_static_unknown",
            "propagation_static_unknown",
            "observation_static_unknown",
            "discrimination_static_unknown",
            "static_limitation_unclassified",
        ]
    );
}

#[test]
fn evidence_record_normalizes_static_limitation_categories() {
    for (stage, state, reason, expected) in [
        (
            "activate",
            "unknown",
            "constructor_field_owner_ambiguous: exact field observer found",
            "constructor_field_owner_ambiguous",
        ),
        (
            "activate",
            "unknown",
            "No direct owner call observed for value-insensitive seam `Vec::new()`",
            "activation_owner_call_absent",
        ),
        (
            "activate",
            "unknown",
            "owner call target is unresolved for value-insensitive seam `Vec::new()`",
            "activation_owner_call_unresolved",
        ),
        (
            "activate",
            "unknown",
            "No concrete activation values observed for seam `threshold`",
            "activation_value_unresolved",
        ),
        (
            "activate",
            "unknown",
            "Field assignment value is unresolved for seam `file.version == SUPPORTED_VERSION`",
            "field_assignment_value_unresolved",
        ),
        (
            "activate",
            "unknown",
            "activation_boundary_input_unresolved: Boundary activation operand is iterator-derived for seam `idx >= offset`; add analyzer support for iterator boundary operand resolution before emitting an actionable repair packet",
            "activation_boundary_input_unresolved",
        ),
        (
            "activate",
            "unknown",
            "cross-file constant boundary is unresolved",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "operand comes from a cross file definition",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "operand is an unresolved constant",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "constant boundary has no literal",
            "cross_file_constant_unresolved",
        ),
        (
            "activate",
            "unknown",
            "macro expansion hides literal",
            "macro_generated_value",
        ),
        (
            "observe",
            "unknown",
            "opaque fixture hides field",
            "opaque_helper_call",
        ),
        (
            "propagate",
            "unknown",
            "opaque dispatch target",
            "dynamic_dispatch",
        ),
        (
            "propagate",
            "unknown",
            "side effect is unobserved",
            "side_effect_sink_unknown",
        ),
        (
            "propagate",
            "unknown",
            "effect sink is unobserved",
            "side_effect_sink_unknown",
        ),
        (
            "activate",
            "unknown",
            "no literal activation values",
            "activation_value_unresolved",
        ),
        (
            "classification",
            "unknown",
            "missing fact",
            "opaque_static_evidence",
        ),
        (
            "observe",
            "opaque",
            "missing fact",
            "opaque_static_evidence",
        ),
        (
            "activate",
            "unknown",
            "macro generated value hides literal",
            "macro_generated_value",
        ),
        (
            "observe",
            "unknown",
            "opaque helper hides field",
            "opaque_helper_call",
        ),
        (
            "propagate",
            "unknown",
            "dynamic dispatch target is opaque",
            "dynamic_dispatch",
        ),
        (
            "observe",
            "unknown",
            "mock expectation shape is unsupported",
            "unsupported_mock_shape",
        ),
        (
            "observe",
            "unknown",
            "snapshot field is unknown",
            "snapshot_field_unknown",
        ),
        (
            "propagate",
            "unknown",
            "side-effect sink is unknown",
            "side_effect_sink_unknown",
        ),
        (
            "classification",
            "opaque",
            "seam is classified opaque",
            "opaque_static_evidence",
        ),
        (
            "reach",
            "unknown",
            "no related tests",
            "reachability_static_unknown",
        ),
        (
            "activate",
            "unknown",
            "missing fact",
            "activation_static_unknown",
        ),
        (
            "propagate",
            "unknown",
            "missing sink",
            "propagation_static_unknown",
        ),
        (
            "observe",
            "unknown",
            "missing oracle",
            "observation_static_unknown",
        ),
        (
            "discriminate",
            "unknown",
            "missing exact assertion",
            "discrimination_static_unknown",
        ),
        (
            "unknown",
            "unknown",
            "missing stage",
            "static_limitation_unclassified",
        ),
    ] {
        assert_eq!(
            legacy_static_limitation_category(stage, state, reason).as_str(),
            expected,
            "unexpected category for {stage}/{state}: {reason}"
        );
    }

    for (category, expected) in [
        (
            "constructor_field_owner_ambiguous",
            "analysis/constructor-field-observation",
        ),
        (
            "activation_owner_call_absent",
            "analysis/owner-call-absence-triage",
        ),
        (
            "activation_owner_call_absent_call_presence_target_affinity",
            "analysis/call-presence-target-affinity-owner-call-tracing",
        ),
        (
            "activation_owner_call_absent_assertion_target_affinity",
            "analysis/assertion-target-affinity-owner-call-tracing",
        ),
        (
            "activation_owner_call_absent_affinity_only",
            "analysis/related-test-affinity-owner-call-tracing",
        ),
        (
            "activation_owner_call_absent_same_file_only",
            "analysis/same-file-owner-call-tracing",
        ),
        (
            "activation_owner_call_unresolved",
            "analysis/related-test-ranking-audit-fixes",
        ),
        (
            "activation_boundary_input_unresolved",
            "analysis/local-computed-boundary-operand-resolution",
        ),
        (
            "activation_value_unresolved",
            "analysis/value-resolution-audit-fixes",
        ),
        (
            "field_assignment_value_unresolved",
            "analysis/field-assignment-value-resolution",
        ),
        (
            "cross_file_constant_unresolved",
            "analysis/cross-file-constant-resolution",
        ),
        (
            "macro_generated_value",
            "analysis/macro-generated-value-fixtures",
        ),
        (
            "opaque_helper_call",
            "analysis/oracle-semantics-audit-fixes",
        ),
        ("dynamic_dispatch", "calibration/runtime-fixtures-v3"),
        (
            "unsupported_mock_shape",
            "analysis/oracle-semantics-audit-fixes",
        ),
        (
            "snapshot_field_unknown",
            "analysis/oracle-semantics-audit-fixes",
        ),
        (
            "side_effect_sink_unknown",
            "analysis/oracle-semantics-audit-fixes",
        ),
        (
            "opaque_static_evidence",
            "analysis/static-limitation-taxonomy",
        ),
        (
            "reachability_static_unknown",
            "analysis/related-test-ranking-audit-fixes",
        ),
        (
            "activation_static_unknown",
            "analysis/static-limitation-taxonomy",
        ),
        (
            "propagation_static_unknown",
            "analysis/static-limitation-taxonomy",
        ),
        (
            "observation_static_unknown",
            "analysis/oracle-semantics-audit-fixes",
        ),
        (
            "discrimination_static_unknown",
            "analysis/oracle-semantics-audit-fixes",
        ),
        (
            "static_limitation_unclassified",
            "analysis/static-limitation-taxonomy",
        ),
        ("unknown", "analysis/static-limitation-taxonomy"),
    ] {
        assert_eq!(
            static_limitation_repair_route(category),
            expected,
            "unexpected repair route for {category}"
        );
    }
}

#[test]
fn evidence_record_alignment_helpers_cover_non_actionable_states() {
    let not_policy_relevant = sample_actionability("not_policy_relevant", "no user action", false);
    let strong = sample_classified(StageState::Yes, SeamGripClass::StronglyGripped);
    let intentional = sample_classified(StageState::Yes, SeamGripClass::Intentional);
    let unknown = sample_classified(StageState::Yes, SeamGripClass::Suppressed);

    assert_eq!(
        gap_state_for(&strong, &not_policy_relevant),
        "already_observed"
    );
    assert_eq!(
        gap_state_for(&intentional, &not_policy_relevant),
        "internal_only"
    );
    assert_eq!(gap_state_for(&unknown, &not_policy_relevant), "unknown");
    assert_eq!(canonical_item_kind_for("already_observed"), "observed");
    assert_eq!(canonical_item_kind_for("internal_only"), "no_action");
    assert_eq!(canonical_item_kind_for("unknown"), "evidence");
    assert_eq!(
        alignment_actionability_for(&strong, &not_policy_relevant),
        "already_observed"
    );
    assert_eq!(
        alignment_actionability_for(&intentional, &not_policy_relevant),
        "no_action"
    );
    assert_eq!(
        alignment_actionability_for(
            &unknown,
            &sample_actionability("actionable_focused_test", "add focused test", true)
        ),
        "add_focused_test"
    );
    assert_eq!(
        alignment_actionability_for(&unknown, &not_policy_relevant),
        "unknown"
    );

    let recommendation = sample_recommendation("fallback repair");
    assert_eq!(
        recommended_repair_for(
            "already_observed",
            &recommendation,
            &not_policy_relevant,
            &[]
        ),
        "No new RIPR action; current static evidence already observes this seam."
    );
    assert_eq!(
        recommended_repair_for("internal_only", &recommendation, &not_policy_relevant, &[]),
        "No user test action in documented scope."
    );
    assert_eq!(
        recommended_repair_for("unknown", &recommendation, &not_policy_relevant, &[]),
        "fallback repair"
    );
    assert_eq!(
        recommended_repair_for(
            "static_limitation",
            &recommendation,
            &not_policy_relevant,
            &[sample_static_limitation(
                "opaque_helper_call",
                "analysis/oracle-semantics-audit-fixes"
            )],
        ),
        "Inspect static limitation `opaque_helper_call` via `analysis/oracle-semantics-audit-fixes`."
    );

    let unknown_confidence = alignment_confidence_for("unknown", &[]);
    assert_eq!(unknown_confidence.basis, "unknown");
    assert_eq!(
        unknown_confidence.notes,
        vec!["no imported runtime calibration data"]
    );
    let limited_confidence = alignment_confidence_for(
        "static_limitation",
        &[sample_static_limitation(
            "opaque_helper_call",
            "analysis/oracle-semantics-audit-fixes",
        )],
    );
    assert_eq!(limited_confidence.basis, "static_only");
    assert_eq!(
        limited_confidence.notes[1],
        "static limitation: opaque_helper_call"
    );
}

#[test]
fn presentation_text_json_serializes_nullable_alignment_fields() {
    let presentation_text = EvidenceRecordPresentationText {
        visibility: "unknown".to_string(),
        observer: "unknown".to_string(),
        actionability: "inspect_visibility".to_string(),
        source_kind: "const_decl".to_string(),
        canonical_group_reason: Some("declaration_and_literal_same_text_constant".to_string()),
        recommended_observer: "cli_help_output".to_string(),
    };

    let json = presentation_text_json(&presentation_text);

    assert_eq!(json["visibility"], "unknown");
    assert_eq!(json["observer"], "unknown");
    assert_eq!(json["actionability"], "inspect_visibility");
    assert_eq!(json["source_kind"], "const_decl");
    assert_eq!(
        json["canonical_group_reason"],
        "declaration_and_literal_same_text_constant"
    );
    assert_eq!(json["recommended_observer"], "cli_help_output");
}

#[test]
fn evidence_record_carries_supplied_canonical_gap_identity() {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let canonical_gap = CanonicalGapIdentity {
        id: "gap:abc123".to_string(),
        group_size: 3,
        reason: crate::analysis::canonical_gap::CANONICAL_GAP_REASON,
        owner: "pricing::discounted_total".to_string(),
        seam_kind: "predicate_boundary".to_string(),
        flow_sink: "return_value".to_string(),
        missing_discriminator: "amount == threshold".to_string(),
        assertion_shape: "exact_return_value".to_string(),
    };

    let record = evidence_record_for(&entry, Some(&canonical_gap));
    let json = evidence_record_json_value(&record);

    assert_eq!(json["canonical_gap_id"], "gap:abc123");
    assert_eq!(json["canonical_gap_group_size"], 3);
    assert_eq!(
        json["canonical_gap_reason"],
        crate::analysis::canonical_gap::CANONICAL_GAP_REASON
    );
    assert_eq!(json["canonical_item"]["canonical_gap_id"], "gap:abc123");
    assert_eq!(json["canonical_item"]["raw_group_size"], 3);
    assert_eq!(
        json["canonical_item"]["group_reason"],
        crate::analysis::canonical_gap::CANONICAL_GAP_REASON
    );
    assert_eq!(
        json["canonical_item"]["primary_anchor"]["reason"],
        "canonical_group_primary_raw_finding"
    );
    assert_eq!(
        json["canonical_item"]["raw_spans"][0]["file"],
        "src/pricing.rs"
    );
}

/// #17620: human surfaces show the public `ripr repair` spelling of the exact
/// seam-bound start, and leave every other command as it is.
#[test]
fn public_repair_start_spelling_rewrites_only_the_seam_bound_template() {
    assert_eq!(
        public_repair_start_spelling(
            "ripr agent repair --root . --seam-id e29865ec602d0f36 --phase before"
        )
        .as_deref(),
        Some("ripr repair e29865ec602d0f36 --root .")
    );
    assert_eq!(
        public_repair_start_spelling(
            "ripr agent repair --root 'my repo' --seam-id seam-b --phase before"
        )
        .as_deref(),
        Some("ripr repair seam-b --root 'my repo'")
    );
    assert_eq!(
        public_repair_start_spelling("ripr agent repair --root . --seam-id seam_b --phase before")
            .as_deref(),
        Some("ripr repair seam_b --root .")
    );
    for unchanged in [
        "ripr agent repair --gap-id gap:ts:x --base main --root . --phase before",
        "ripr agent repair --root . --store s --seam-id abc --phase before",
        "ripr agent repair --root . --seam-id abc --phase after",
        "ripr agent repair --root . --seam-id 'a b' --phase before",
        "ripr agent repair --root  --seam-id abc --phase before",
        "ripr agent repair --root . --seam-id  --phase before",
        "ripr check --root .",
        "",
    ] {
        assert_eq!(public_repair_start_spelling(unchanged), None, "{unchanged}");
        assert_eq!(displayed_repair_start(unchanged), unchanged);
    }
}

/// #19062: the record's repair start follows the configuration the start
/// gate reads. A class turned off under `[severity.seams]`, or for the seam's
/// file by an `[[overrides]]` row, withholds `canonical_item.repair_command`;
/// no configuration, the default one, and an override for another file keep
/// it. `gap_state` stays as it was.
#[test]
fn configured_off_class_or_file_withholds_the_record_repair_start() -> Result<(), String> {
    let entry = sample_classified(StageState::Yes, SeamGripClass::WeaklyGripped);
    let command = |config: Option<&crate::config::RiprConfig>| {
        evidence_record_for(&entry, None)
            .with_repair_start_gate(&entry, config)
            .canonical_item
            .repair_command
    };
    let Some(start) = command(None) else {
        return Err("the sample seam must carry a repair start without configuration".to_string());
    };
    let parse = crate::config::tests_only_parse;
    let keeps = [
        ("default", parse("")?),
        (
            "override for another file",
            parse("[[overrides]]\npath = \"other/**\"\nseverity.seams.weakly_gripped = \"off\"\n")?,
        ),
        (
            "another class off",
            parse("[severity.seams]\nungripped = \"off\"\n")?,
        ),
    ];
    for (label, config) in &keeps {
        if command(Some(config)).as_deref() != Some(start.as_str()) {
            return Err(format!("{label}: the record must keep its repair start"));
        }
    }
    let withholds = [
        (
            "class off",
            parse("[severity.seams]\nweakly_gripped = \"off\"\n")?,
        ),
        (
            "override for the seam's file",
            parse("[[overrides]]\npath = \"src/**\"\nseverity.seams.weakly_gripped = \"off\"\n")?,
        ),
    ];
    for (label, config) in &withholds {
        let record = evidence_record_for(&entry, None).with_repair_start_gate(&entry, Some(config));
        if record.canonical_item.repair_command.is_some() {
            return Err(format!(
                "{label}: the record must withhold the repair start"
            ));
        }
        if record.canonical_item.gap_state != "actionable" {
            return Err(format!(
                "{label}: gap_state must stay actionable, got {}",
                record.canonical_item.gap_state
            ));
        }
    }
    Ok(())
}
