mod case_identity;

use super::{
    COLLECTION_CONTENTS_CHECK_EVIDENCE, ClassifiedSeam, RepairPacketIneligibility,
    RepairTargetSelection, SAFE_TEST_TARGET_EVIDENCE, UNCONFIRMED_ACTIVATION_EVIDENCE,
    collection_contents_check_suggestion, cross_language_oracle_visibility_unresolved,
    discriminator_fact_matches, first_plain_missing_check, humanize_evidence,
    is_safe_for_repair_packet, repair_packet_eligibility, repair_packet_queue_visible,
};
use crate::analysis::new_test_target::{
    NewTestKind, NewTestProposalProvenance, NewTestTargetAdmission, NewTestTargetProposal,
};
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::{
    RelatedTestGrip, RelationConfidence, TestGripEvidence, TestTargetEvidence,
};
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, OracleKind, OracleStrength,
    RelationReason, StageEvidence, StageState,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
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
}

fn rust_related_test(relation_reason: RelationReason) -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "below_threshold_has_no_discount".to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line: 12,
        test_target: Some(TestTargetEvidence::fixture(
            "below_threshold_has_no_discount",
            Path::new("tests/pricing.rs"),
            12,
        )),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_string(),
        relation_reason,
        relation_confidence: RelationConfidence::High,
    }
}

fn other_arm_error_pin_related_test() -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "pins_the_err_arm".to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        line: 12,
        test_target: Some(TestTargetEvidence::fixture(
            "pins_the_err_arm",
            Path::new("tests/pricing.rs"),
            12,
        )),
        oracle_kind: OracleKind::ExactErrorVariant,
        oracle_strength: OracleStrength::None,
        evidence_summary:
            "exact error-variant assertion on a different arm than this seam's returned value"
                .to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    }
}

fn external_related_test() -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "fetch blob resizes".to_string(),
        file: PathBuf::from("test/js/web/fetch/blob.test.ts"),
        line: 9,
        test_target: Some(TestTargetEvidence::fixture(
            "fetch blob resizes",
            Path::new("test/js/web/fetch/blob.test.ts"),
            9,
        )),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "external observer assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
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
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::Yes),
            observed_values: Vec::new(),
            missing_discriminators: vec![MissingDiscriminatorFact {
                value: "discount_threshold (equality boundary)".to_string(),
                reason: "observed values do not include the equality-boundary case".to_string(),
                flow_sink: None,
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }],
            new_test_target: None,
            statically_contradicted_related_tests: 0,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class,
    }
}

fn inline_unit_admission() -> NewTestTargetAdmission {
    NewTestTargetAdmission {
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
    }
}

/// #11402: a push seam whose stages localize the sink, with or without
/// the propagation marker for a local read back by a pinning count.
pub(super) fn push_seam(kind: SeamKind, marked: bool) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        "src/lib.rs",
        "log_line",
        kind,
        2,
        40,
        "buf.push(msg.to_uppercase())",
        RequiredDiscriminator::Effect {
            sink: "buf.push(msg.to_uppercase())".to_string(),
        },
        ExpectedSink::SideEffect,
    );
    let mut entry = classified_with(
        seam,
        SeamGripClass::WeaklyGripped,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );
    entry.evidence.missing_discriminators.clear();
    entry.evidence.discriminate = stage(StageState::Weak);
    entry.evidence.propagate = StageEvidence::new(
        StageState::Yes,
        Confidence::Low,
        if marked {
            format!(
                "Static propagation to `side_effect` sink is yes; {}",
                crate::analysis::test_grip_evidence::PUSHED_COLLECTION_COUNT_PINNED
            )
        } else {
            "Static propagation to `side_effect` sink is yes".to_string()
        },
    );
    entry
}

#[test]
fn collection_contents_next_step_gate_matches_the_repair_route_decision() {
    use super::seam_needs_collection_contents_guidance;

    // The next-step gate and the route's own contents-check proposal read
    // the same marker, so wording and refusal cannot disagree (#12456).
    let marked = push_seam(SeamKind::SideEffect, true);
    assert!(seam_needs_collection_contents_guidance(
        &marked.seam,
        &marked.evidence
    ));
    // Same stages and push shape, but not followed to a count-pinned
    // local: the mock-expectation wording stays.
    let unmarked = push_seam(SeamKind::SideEffect, false);
    assert!(!seam_needs_collection_contents_guidance(
        &unmarked.seam,
        &unmarked.evidence
    ));
    // A call-presence seam is not the changed pushed value.
    let call = push_seam(SeamKind::CallPresence, true);
    assert!(!seam_needs_collection_contents_guidance(
        &call.seam,
        &call.evidence
    ));
}

#[test]
fn contents_check_test_name_is_one_snake_case_name() -> Result<(), String> {
    // #12711: the stub and the brief share this name, so a capitalised or
    // doubled-underscore function name gives both the same answer.
    for (owner, want) in [
        ("log_line", "log_line_full_contents"),
        ("logLine", "log_line_full_contents"),
        ("log__line", "log__line_full_contents"),
    ] {
        let got = super::collection_contents_test_name(owner);
        if got != want {
            return Err(format!("{owner}: got {got}, want {want}"));
        }
    }
    Ok(())
}

#[test]
fn contents_check_suggestion_needs_a_ready_headline_route() -> Result<(), String> {
    // #12711: the grip-class ceiling parks a route but keeps its proposed
    // check and evidence, so the suggestion must read readiness and class.
    let ready = push_seam(SeamKind::SideEffect, true);
    let readiness = repair_packet_eligibility(&ready).readiness;
    if !collection_contents_check_suggestion(&ready, &readiness)
        .is_some_and(|text| text.contains("full contents of `buf`"))
    {
        return Err(format!(
            "a ready marked push must get the suggestion: {readiness:?}"
        ));
    }
    let mut parked = Vec::new();
    for class in [
        SeamGripClass::Suppressed,
        SeamGripClass::Intentional,
        SeamGripClass::StronglyGripped,
    ] {
        let mut entry = push_seam(SeamKind::SideEffect, true);
        entry.class = class;
        parked.push((format!("{class:?}"), entry));
    }
    let mut no_target = push_seam(SeamKind::SideEffect, true);
    for test in &mut no_target.evidence.related_tests {
        let mut untargeted = (**test).clone();
        untargeted.test_target = None;
        *test = std::sync::Arc::new(untargeted);
    }
    parked.push(("no test target".to_string(), no_target));
    for (case, entry) in parked {
        let readiness = repair_packet_eligibility(&entry).readiness;
        // The fixture keeps the proposed check and its evidence, so only
        // the readiness and class gate can refuse the suggestion.
        if readiness.proposed_oracle != Some(OracleKind::WholeObjectEquality)
            || !readiness
                .present_evidence
                .iter()
                .any(|fact| fact == COLLECTION_CONTENTS_CHECK_EVIDENCE)
        {
            return Err(format!(
                "{case}: fixture must keep the proposal: {readiness:?}"
            ));
        }
        if readiness.proposes_collection_contents_check(entry.class)
            || collection_contents_check_suggestion(&entry, &readiness).is_some()
        {
            return Err(format!(
                "{case}: a parked route must get no suggestion: {readiness:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn contents_check_is_proposed_only_for_a_marked_side_effect_push() -> Result<(), String> {
    let ready = repair_packet_eligibility(&push_seam(SeamKind::SideEffect, true));
    if !ready.eligible()
        || !ready
            .readiness
            .proposes_collection_contents_check(SeamGripClass::WeaklyGripped)
        || ready.readiness.proposed_oracle != Some(OracleKind::WholeObjectEquality)
        || !ready
            .readiness
            .present_evidence
            .iter()
            .any(|fact| fact == COLLECTION_CONTENTS_CHECK_EVIDENCE)
    {
        return Err(format!("marked side-effect push must start: {ready:?}"));
    }
    for (kind, marked) in [
        (SeamKind::SideEffect, false),
        (SeamKind::CallPresence, true),
        (SeamKind::CallPresence, false),
    ] {
        let refused = repair_packet_eligibility(&push_seam(kind, marked));
        if refused.eligible()
            || refused
                .readiness
                .proposes_collection_contents_check(SeamGripClass::WeaklyGripped)
            || refused.readiness.proposed_oracle.is_some()
            || !refused
                .readiness
                .missing_evidence
                .iter()
                .any(|fact| fact == COLLECTION_CONTENTS_CHECK_EVIDENCE)
        {
            return Err(format!(
                "{kind:?} marked={marked} must miss the contents check: {refused:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn reachable_unrevealed_with_unknown_activation_names_activation_need() -> Result<(), String> {
    // #12257: class moved to reachable_unrevealed but activation stage
    // can still be unknown; the missing list must keep the activation item.
    let mut entry = classified_with(
        boundary_seam(),
        SeamGripClass::ReachableUnrevealed,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );
    // No producer-owned boundary fact, so the route is not ready.
    entry.evidence.missing_discriminators.clear();
    entry.evidence.activate = stage(StageState::Unknown);
    let readiness = repair_packet_eligibility(&entry).readiness;
    const ACTIVATION: &str = UNCONFIRMED_ACTIVATION_EVIDENCE;
    if !readiness
        .missing_evidence
        .iter()
        .any(|item| item == ACTIVATION)
    {
        return Err(format!(
            "missing list must name unknown activation: {:?}",
            readiness.missing_evidence
        ));
    }
    Ok(())
}

#[test]
fn a_ready_route_with_unknown_activation_lists_nothing_missing() -> Result<(), String> {
    // #12257: the repair card prints `repair_ready` beside the missing list,
    // so a ready route must not name an unconfirmed stage as missing.
    let mut entry = classified_with(
        boundary_seam(),
        SeamGripClass::ReachableUnrevealed,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );
    entry.evidence.activate = stage(StageState::Unknown);
    let readiness = repair_packet_eligibility(&entry).readiness;
    if !readiness.is_repair_ready() || !readiness.missing_evidence.is_empty() {
        return Err(format!(
            "a ready route must list nothing missing: {readiness:?}"
        ));
    }
    Ok(())
}

#[test]
fn weakly_gripped_with_unknown_activation_does_not_gain_the_activation_need() -> Result<(), String>
{
    // Negative control for #12257: the activation item is reachable_unrevealed-only.
    let mut entry = classified_with(
        boundary_seam(),
        SeamGripClass::WeaklyGripped,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );
    entry.evidence.activate = stage(StageState::Unknown);
    let readiness = repair_packet_eligibility(&entry).readiness;
    const ACTIVATION: &str = UNCONFIRMED_ACTIVATION_EVIDENCE;
    if readiness
        .missing_evidence
        .iter()
        .chain(readiness.required_evidence.iter())
        .any(|item| item == ACTIVATION)
    {
        return Err(format!(
            "weakly_gripped must not gain the activation item from an unknown stage: {readiness:?}"
        ));
    }
    Ok(())
}

#[test]
fn humanize_evidence_maps_each_discriminator_kind_to_plain_words() -> Result<(), String> {
    let cases = [
        (
            "producer-owned missing discriminator fact: boundary_value",
            "a test assertion that pins the changed boundary value exactly",
        ),
        (
            "producer-owned missing discriminator fact: error_variant",
            "a test assertion that observes the changed error variant",
        ),
        (
            "producer-owned missing discriminator fact: return_value",
            "a test assertion that checks the changed return value",
        ),
        (
            "producer-owned missing discriminator fact: field_value",
            "a test assertion that checks the changed field value",
        ),
        (
            "producer-owned missing discriminator fact: effect",
            "a test that observes the changed effect",
        ),
        (
            "producer-owned missing discriminator fact: match_arm_taken",
            "a test assertion that pins which match arm runs",
        ),
        (
            "producer-owned missing discriminator fact: call_site",
            "a test that reaches the changed call",
        ),
        // #10691: the internal "observable sink" noun is rendered in words.
        (
            "observable sink localization",
            "a way to follow the changed value to something a test can check",
        ),
        // #11402: the contents check the route cannot propose yet.
        (
            COLLECTION_CONTENTS_CHECK_EVIDENCE,
            "an exact count the test checks after the call, such as `assert_eq!(v.len(), 1)`, that would fail if nothing were pushed; until then, check the full contents by hand",
        ),
    ];
    for (internal, plain) in cases {
        if humanize_evidence(internal) != plain {
            return Err(format!(
                "humanize_evidence({internal:?}) must be {plain:?}, got {:?}",
                humanize_evidence(internal)
            ));
        }
        if humanize_evidence(internal).contains("producer-owned") {
            return Err(format!(
                "humanized text leaks the internal phrase: {internal}"
            ));
        }
    }
    Ok(())
}

#[test]
fn humanize_evidence_maps_each_evidence_stage_to_plain_words() -> Result<(), String> {
    let cases = [
        ("activation", "a test input that reaches the changed code"),
        (
            "propagation",
            "a test that follows the changed value through to something it can check",
        ),
        ("observation", "a test that observes the changed behavior"),
        (
            "discrimination",
            "a test assertion that would fail if the changed behavior were wrong",
        ),
        (
            "opaque",
            "code ripr cannot see into statically, so a test must check it by hand",
        ),
        ("unknown", "more static evidence about the changed behavior"),
    ];
    for (stage, plain) in cases {
        let internal = format!("incomplete evidence stage: {stage}");
        let got = humanize_evidence(&internal);
        if got != plain || got.contains("evidence stage") {
            return Err(format!("{internal:?} must render {plain:?}, got {got:?}"));
        }
    }
    Ok(())
}

/// #19156: the first missing evidence a reader can act on. Placement codes,
/// the opaque stage and the collection-contents sentence are skipped, in any
/// position, and a list of only those names nothing.
#[test]
fn first_plain_missing_check_skips_codes_that_name_no_check() {
    let list = |items: &[&str]| {
        items
            .iter()
            .map(|item| item.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        first_plain_missing_check(&list(&[
            SAFE_TEST_TARGET_EVIDENCE,
            "incomplete evidence stage: opaque",
            COLLECTION_CONTENTS_CHECK_EVIDENCE,
            "producer-owned missing discriminator fact: field_value",
            "producer-owned missing discriminator fact: return_value",
        ])),
        Some("a test assertion that checks the changed field value".to_string())
    );
    assert_eq!(
        first_plain_missing_check(&list(&["incomplete evidence stage: propagation"])),
        Some("a test that follows the changed value through to something it can check".to_string())
    );
    assert_eq!(
        first_plain_missing_check(&list(&[
            SAFE_TEST_TARGET_EVIDENCE,
            "new test proposal blocked: file collision",
            "incomplete evidence stage: opaque",
            COLLECTION_CONTENTS_CHECK_EVIDENCE,
        ])),
        None
    );
    assert_eq!(
        first_plain_missing_check(&list(&[UNCONFIRMED_ACTIVATION_EVIDENCE])),
        None
    );
    assert_eq!(first_plain_missing_check(&[]), None);
}

/// A missing activation stage is named before an earlier discriminator: the
/// calls ripr saw do not reach the change, so an assertion on them cannot
/// tell it apart (#19167 review).
#[test]
fn first_plain_missing_check_names_missing_activation_before_an_assertion() {
    let missing = [
        "producer-owned missing discriminator fact: boundary_value",
        "incomplete evidence stage: activation",
    ]
    .map(str::to_string);
    assert_eq!(
        first_plain_missing_check(&missing),
        Some("a test input that reaches the changed code".to_string())
    );
}

#[test]
fn unconfirmed_activation_renders_as_unconfirmed_not_missing_input() -> Result<(), String> {
    let got = humanize_evidence(UNCONFIRMED_ACTIVATION_EVIDENCE);
    if got != "static confirmation that a test input reaches the changed code" {
        return Err(format!(
            "unconfirmed activation must keep its uncertainty, got {got:?}"
        ));
    }
    Ok(())
}

#[test]
fn humanize_evidence_falls_back_and_passes_non_fact_strings_through() -> Result<(), String> {
    let unknown = humanize_evidence("producer-owned missing discriminator fact: future_kind");
    if unknown.contains("producer-owned") || unknown.contains("future_kind") {
        return Err(format!(
            "unknown kind must not leak internal spelling, got {unknown:?}"
        ));
    }
    // #11025: a stage this table does not know passes through unchanged.
    for already_plain in [
        "safe test target",
        "incomplete evidence stage: future_stage",
    ] {
        if humanize_evidence(already_plain) != already_plain {
            return Err(format!(
                "non-fact evidence must pass through unchanged, got {:?}",
                humanize_evidence(already_plain)
            ));
        }
    }
    Ok(())
}

#[test]
fn readiness_data_keeps_internal_strings_for_machine_consumers() -> Result<(), String> {
    // #10644 control: the humanizer is a render-boundary translation
    // only; the producer-owned readiness vectors that JSON and card wire
    // data carry must keep the stable internal strings.
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    entry.evidence.new_test_target = Some(inline_unit_admission());
    let readiness = repair_packet_eligibility(&entry).readiness;
    if !readiness
        .required_evidence
        .iter()
        .any(|evidence| evidence.starts_with("producer-owned missing discriminator fact"))
    {
        return Err(format!(
            "machine readiness must keep the internal string: {:?}",
            readiness.required_evidence
        ));
    }
    Ok(())
}

#[test]
fn producer_owned_inline_unit_proposal_is_a_safe_target() -> Result<(), String> {
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    entry.evidence.new_test_target = Some(inline_unit_admission());
    let eligibility = repair_packet_eligibility(&entry);
    match &eligibility.readiness.target_selection {
        RepairTargetSelection::Proposed(proposal) => {
            assert_eq!(proposal.kind, NewTestKind::InlineUnit);
        }
        other => return Err(format!("expected Proposed InlineUnit, got {other:?}")),
    }
    assert!(eligibility.readiness.is_repair_ready());
    assert!(eligibility.eligible());
    Ok(())
}

#[test]
fn existing_target_stays_preferred_when_an_inline_proposal_is_also_present() -> Result<(), String> {
    let mut entry = classified_with(
        boundary_seam(),
        SeamGripClass::WeaklyGripped,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );
    entry.evidence.new_test_target = Some(inline_unit_admission());
    match repair_packet_eligibility(&entry).readiness.target_selection {
        RepairTargetSelection::Existing(_) => Ok(()),
        other => Err(format!("Existing must outrank Proposed, got {other:?}")),
    }
}

#[test]
fn refused_direct_owner_target_does_not_fall_through_to_proposed() -> Result<(), String> {
    let mut related = rust_related_test(RelationReason::DirectOwnerCall);
    related.test_target = None;
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, vec![related]);
    entry.evidence.new_test_target = Some(inline_unit_admission());
    let eligibility = repair_packet_eligibility(&entry);
    match eligibility.readiness.target_selection {
        RepairTargetSelection::Missing => {}
        other => {
            return Err(format!(
                "refused DirectOwnerCall must stay Missing, not fall through to {other:?}"
            ));
        }
    }
    if eligibility.eligible() || eligibility.readiness.is_repair_ready() {
        return Err("failed existing-target authority must not keep a repair packet".to_string());
    }
    Ok(())
}

#[test]
fn advisory_related_observer_does_not_block_producer_owned_proposal() -> Result<(), String> {
    for reason in [
        RelationReason::WeakTokenSubstring,
        RelationReason::SameModule,
        RelationReason::ImportPathAffinity,
    ] {
        let mut related = rust_related_test(reason);
        related.test_target = None;
        let mut entry =
            classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, vec![related]);
        entry.evidence.new_test_target = Some(inline_unit_admission());
        let eligibility = repair_packet_eligibility(&entry);
        match &eligibility.readiness.target_selection {
            RepairTargetSelection::Proposed(proposal)
                if proposal.kind == NewTestKind::InlineUnit => {}
            other => {
                return Err(format!(
                    "{reason:?}: advisory observer must not block Proposed, got {other:?}"
                ));
            }
        }
        if !eligibility.eligible() || !eligibility.readiness.is_repair_ready() {
            return Err(format!(
                "{reason:?}: independently admitted proposal must stay eligible"
            ));
        }
    }
    Ok(())
}

#[test]
fn producer_owned_integration_proposal_is_a_safe_target() -> Result<(), String> {
    let mut entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());
    let mut admission = inline_unit_admission();
    if let Some(proposal) = admission.proposal.as_mut() {
        proposal.kind = NewTestKind::Integration;
        proposal.file = PathBuf::from("tests/pricing.rs");
    }
    entry.evidence.new_test_target = Some(admission);
    match repair_packet_eligibility(&entry).readiness.target_selection {
        RepairTargetSelection::Proposed(proposal) => {
            assert_eq!(proposal.kind, NewTestKind::Integration);
            Ok(())
        }
        other => Err(format!("expected Proposed Integration, got {other:?}")),
    }
}

#[test]
fn repair_ready_headline_seam_is_safe_for_repair_packet() -> Result<(), String> {
    let entry = classified_with(
        boundary_seam(),
        SeamGripClass::WeaklyGripped,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );

    let eligibility = repair_packet_eligibility(&entry);
    assert!(eligibility.eligible());
    assert_eq!(eligibility.ineligibility, None);
    assert!(is_safe_for_repair_packet(&entry));
    assert!(eligibility.readiness.is_repair_ready());
    assert!(repair_packet_queue_visible(&entry));
    Ok(())
}

fn returned_value_entry(expression: &str, kind: SeamKind, reach: StageState) -> ClassifiedSeam {
    let mut entry = classified_with(
        RepoSeam::new(
            "src/pricing.rs",
            "pricing::is_bulk",
            kind,
            42,
            88,
            expression,
            RequiredDiscriminator::ReturnValue {
                description: expression.to_string(),
            },
            ExpectedSink::ReturnValue,
        ),
        SeamGripClass::WeaklyGripped,
        vec![rust_related_test(RelationReason::DirectOwnerCall)],
    );
    entry.evidence.reach = stage(reach);
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
        value: expression.to_string(),
        reason: "no related test asserts the exact changed return value".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }];
    entry
}

#[test]
fn a_reached_returned_ordering_comparison_is_no_repair_start() {
    const BOUNDARY: &str = "producer-owned missing discriminator fact: boundary_value";
    for expression in [
        "s.len() >= 8",
        "self.t <= 5",
        "return total > LIMIT;",
        "8 < count",
    ] {
        let entry = returned_value_entry(expression, SeamKind::ReturnValue, StageState::Yes);
        let eligibility = repair_packet_eligibility(&entry);
        assert_eq!(
            eligibility.ineligibility,
            Some(RepairPacketIneligibility::RouteNotReady),
            "{expression}"
        );
        assert_eq!(
            eligibility.readiness.missing_evidence,
            [BOUNDARY],
            "{expression}"
        );
        // Still shown to an agent, as something to inspect.
        assert!(repair_packet_queue_visible(&entry), "{expression}");
    }
}

#[test]
fn other_returned_values_keep_their_repair_start() {
    for expression in [
        "a + 7",
        // An input on either side of `==` can tell.
        "kind == 3",
        "total > 10 && member",
        "limits.contains(total > 10)",
        "items.iter().sum::<u64>() + 1",
        "|total| total > 10",
    ] {
        let entry = returned_value_entry(expression, SeamKind::ReturnValue, StageState::Yes);
        assert_eq!(
            repair_packet_eligibility(&entry).ineligibility,
            None,
            "{expression}"
        );
    }
    // The first test of code no test reaches is a repair of its own.
    let entry = returned_value_entry("s.len() >= 8", SeamKind::ReturnValue, StageState::No);
    assert_eq!(repair_packet_eligibility(&entry).ineligibility, None);
}

#[test]
fn headline_seam_without_route_readiness_is_fail_closed() -> Result<(), String> {
    let entry = classified_with(boundary_seam(), SeamGripClass::WeaklyGripped, Vec::new());

    let eligibility = repair_packet_eligibility(&entry);
    assert!(!eligibility.eligible());
    assert_eq!(
        eligibility.ineligibility,
        Some(RepairPacketIneligibility::RouteNotReady)
    );
    assert!(!is_safe_for_repair_packet(&entry));
    assert!(repair_packet_queue_visible(&entry));
    Ok(())
}

#[test]
fn non_headline_classes_are_fail_closed_with_typed_reason() -> Result<(), String> {
    for class in [
        SeamGripClass::StronglyGripped,
        SeamGripClass::Intentional,
        SeamGripClass::Suppressed,
        SeamGripClass::Opaque,
    ] {
        let entry = classified_with(
            boundary_seam(),
            class,
            vec![rust_related_test(RelationReason::DirectOwnerCall)],
        );
        let eligibility = repair_packet_eligibility(&entry);
        assert!(!eligibility.eligible());
        assert_eq!(
            eligibility.ineligibility,
            Some(RepairPacketIneligibility::ClassNotHeadlineEligible)
        );
    }

    // Queue visibility still matches the historical packet inclusion
    // rule: `Opaque` is queued, governance and gripped classes are not.
    let opaque = classified_with(boundary_seam(), SeamGripClass::Opaque, Vec::new());
    assert!(repair_packet_queue_visible(&opaque));
    let gripped = classified_with(boundary_seam(), SeamGripClass::StronglyGripped, Vec::new());
    assert!(!repair_packet_queue_visible(&gripped));
    let intentional = classified_with(boundary_seam(), SeamGripClass::Intentional, Vec::new());
    assert!(!repair_packet_queue_visible(&intentional));
    Ok(())
}

#[test]
fn external_language_oracle_surface_is_fail_closed_even_when_route_ready() -> Result<(), String> {
    let entry = classified_with(
        boundary_seam(),
        SeamGripClass::WeaklyGripped,
        vec![external_related_test()],
    );

    let eligibility = repair_packet_eligibility(&entry);
    // Plain route readiness alone would have flipped this packet; the
    // authority must stay fail-closed on the cross-language surface.
    assert!(eligibility.readiness.is_repair_ready());
    assert!(!eligibility.eligible());
    assert_eq!(
        eligibility.ineligibility,
        Some(RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved)
    );
    assert!(!is_safe_for_repair_packet(&entry));
    assert!(!repair_packet_queue_visible(&entry));
    Ok(())
}

/// Every routed TypeScript/JavaScript extension, including the modern
/// `.mts`/`.cts` suffixes from #4094, must stay visible to the
/// fail-closed cross-language gate. `.mts`/`.cts` are the discriminating
/// rows: without the shared external-language authority this seam looks
/// repair-ready while its only related test is a TypeScript observer.
#[test]
fn external_language_test_extensions_cover_bridge_language_families() -> Result<(), String> {
    for extension in [
        "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "py", "rb", "java", "c", "cc", "cpp",
        "cxx", "swift", "kt", "kts",
    ] {
        let mut related_test = external_related_test();
        related_test.file = PathBuf::from(format!("tests/bridge.{extension}"));
        let entry = classified_with(
            boundary_seam(),
            SeamGripClass::WeaklyGripped,
            vec![related_test],
        );

        assert!(
            cross_language_oracle_visibility_unresolved(&entry),
            "expected .{extension} related test to remain visible to the external-language gate"
        );
    }

    // Near-miss suffixes stay unknown: admitting routed extensions must not
    // become broad suffix matching, or an unrelated file would block repair.
    for extension in ["rs", "txt", "mt", "mjsx", "ctsx"] {
        let mut related_test = external_related_test();
        related_test.file = PathBuf::from(format!("tests/bridge.{extension}"));
        let entry = classified_with(
            boundary_seam(),
            SeamGripClass::WeaklyGripped,
            vec![related_test],
        );

        assert!(
            !cross_language_oracle_visibility_unresolved(&entry),
            "did not expect .{extension} related test to trigger the external-language gate"
        );
    }

    Ok(())
}

/// End-to-end control for the modern suffixes: a `.mts` related test must
/// produce the same fail-closed ineligibility a `.ts` one does, with the
/// named reason. #4116/#4120 routed `.mts`/`.cts` through the shared
/// extension authority; before that the entry reported repair-ready, which
/// is the fail-open this pin guards. `external_language_test_extensions_
/// cover_bridge_language_families` pins the extension list itself, so this
/// test is the one that fails if the gate stops consulting it.
#[test]
fn modern_ts_related_tests_keep_the_repair_packet_fail_closed() -> Result<(), String> {
    for extension in ["ts", "mts", "cts", "tsx"] {
        let mut related_test = external_related_test();
        related_test.file = PathBuf::from(format!("tests/bridge.{extension}"));
        let entry = classified_with(
            boundary_seam(),
            SeamGripClass::WeaklyGripped,
            vec![related_test],
        );

        let eligibility = repair_packet_eligibility(&entry);
        assert_eq!(
            eligibility.ineligibility,
            Some(RepairPacketIneligibility::CrossLanguageOracleVisibilityUnresolved),
            ".{extension} related test must block the packet with the cross-language reason"
        );
        assert!(
            !is_safe_for_repair_packet(&entry),
            ".{extension} related test must not be repair-ready"
        );
    }
    Ok(())
}

#[test]
fn generic_binding_and_python_words_do_not_hide_a_plain_rust_route() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/metrics.rs",
        "metrics::python_binding_count",
        SeamKind::PredicateBoundary,
        42,
        88,
        "python_binding_count >= binding_total",
        RequiredDiscriminator::BoundaryValue {
            description: "python_binding_count >= binding_total".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let entry = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());

    assert!(!cross_language_oracle_visibility_unresolved(&entry));
    Ok(())
}

#[test]
fn unqualified_python_identifier_does_not_hide_a_plain_rust_route() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/metrics.rs",
        "metrics::python",
        SeamKind::PredicateBoundary,
        42,
        88,
        "value >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "value >= threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let entry = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());

    assert!(!cross_language_oracle_visibility_unresolved(&entry));
    Ok(())
}

#[test]
fn snake_case_bridge_markers_keep_same_test_file_routes_fail_closed() -> Result<(), String> {
    for owner in [
        "metrics::ffi_read",
        "metrics::pyo3_parse",
        "metrics::napi_call",
        "metrics::jni_handle",
        "metrics::uniffi_parse",
        "metrics::wasm_bindgen_bridge",
    ] {
        let seam = RepoSeam::new(
            "src/metrics.rs",
            owner,
            SeamKind::PredicateBoundary,
            42,
            88,
            "value >= discount_threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "value >= discount_threshold".to_string(),
            },
            ExpectedSink::ReturnValue,
        );
        let entry = classified_with(
            seam,
            SeamGripClass::WeaklyGripped,
            vec![rust_related_test(RelationReason::SameTestFile)],
        );

        let eligibility = repair_packet_eligibility(&entry);
        assert!(eligibility.readiness.is_repair_ready());
        assert_eq!(
            eligibility.ineligibility,
            Some(RepairPacketIneligibility::CrossLanguageTestTargetUnresolved),
            "expected {owner} to retain the fail-closed target limitation"
        );
        assert!(!eligibility.eligible());
    }

    Ok(())
}

#[test]
fn specialized_cross_language_markers_still_block_without_external_tests() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/metrics.rs",
        "metrics::from_js_boundary",
        SeamKind::PredicateBoundary,
        42,
        88,
        "from_js_boundary >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "from_js_boundary >= threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let entry = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());

    assert!(cross_language_oracle_visibility_unresolved(&entry));
    Ok(())
}

#[test]
fn exact_python_namespace_marker_still_blocks_without_external_tests() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/metrics.rs",
        "python::parse_record",
        SeamKind::PredicateBoundary,
        42,
        88,
        "record.value >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "record.value >= threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let entry = classified_with(seam, SeamGripClass::WeaklyGripped, Vec::new());

    assert!(cross_language_oracle_visibility_unresolved(&entry));
    Ok(())
}

#[test]
fn cross_language_hint_without_rust_target_context_blocks_the_flip() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/ffi/bindings.rs",
        "ffi::bindings::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    // A Rust related test resolves oracle visibility, but without a
    // direct-owner/helper relation there is no Rust-side target context.
    let entry = classified_with(
        seam,
        SeamGripClass::WeaklyGripped,
        vec![rust_related_test(RelationReason::SameTestFile)],
    );

    let eligibility = repair_packet_eligibility(&entry);
    assert!(!eligibility.eligible());
    assert_eq!(
        eligibility.ineligibility,
        Some(RepairPacketIneligibility::CrossLanguageTestTargetUnresolved)
    );
    assert!(!is_safe_for_repair_packet(&entry));
    assert!(!repair_packet_queue_visible(&entry));
    Ok(())
}

#[test]
fn boundary_matching_requires_the_same_operator_and_operands() {
    let required = RequiredDiscriminator::BoundaryValue {
        description: "amount >= discount_threshold".to_string(),
    };

    assert!(discriminator_fact_matches(
        &required,
        "discount_threshold (equality boundary)"
    ));
    assert!(!discriminator_fact_matches(
        &required,
        "amount != discount_threshold"
    ));
    assert!(!discriminator_fact_matches(
        &required,
        "discount_threshold_cache_key (equality boundary)"
    ));
}

#[test]
fn boundary_matching_accepts_same_operands_from_equality_fact() {
    let required = RequiredDiscriminator::BoundaryValue {
        description: "amount >= discount_threshold".to_string(),
    };

    assert!(discriminator_fact_matches(
        &required,
        "amount == discount_threshold"
    ));
    assert!(!discriminator_fact_matches(
        &required,
        "amount == discount_threshold_cache_key"
    ));
    assert!(!discriminator_fact_matches(
        &required,
        "other_amount == discount_threshold"
    ));
}

#[test]
fn boundary_matching_accepts_literal_equality_fact_for_same_boundary() {
    let required = RequiredDiscriminator::BoundaryValue {
        description: "amount > 10".to_string(),
    };

    assert!(discriminator_fact_matches(&required, "amount == 10"));
    assert!(!discriminator_fact_matches(&required, "amount == 100"));
}

#[test]
fn non_boundary_matching_requires_exact_producer_text() {
    let required = RequiredDiscriminator::FieldValue {
        field: "discount_threshold".to_string(),
    };

    assert!(discriminator_fact_matches(&required, "discount_threshold"));
    assert!(!discriminator_fact_matches(
        &required,
        "discount_threshold_cache_key"
    ));
}

#[test]
fn current_oracle_withholds_a_lone_different_arm_error_pin() -> Result<(), String> {
    let entry = classified_with(
        boundary_seam(),
        SeamGripClass::WeaklyGripped,
        vec![other_arm_error_pin_related_test()],
    );
    assert!(
        repair_packet_eligibility(&entry)
            .readiness
            .current_oracle
            .is_none(),
        "a different-arm pin is not an oracle example to follow"
    );
    Ok(())
}

#[test]
fn current_oracle_prefers_a_followable_test_over_a_different_arm_pin() -> Result<(), String> {
    let mut followable = rust_related_test(RelationReason::DirectOwnerCall);
    followable.oracle_strength = OracleStrength::Weak;
    let kind = followable.oracle_kind.clone();
    let entry = classified_with(
        boundary_seam(),
        SeamGripClass::WeaklyGripped,
        vec![other_arm_error_pin_related_test(), followable],
    );
    assert_eq!(
        repair_packet_eligibility(&entry).readiness.current_oracle,
        Some(kind)
    );
    Ok(())
}
