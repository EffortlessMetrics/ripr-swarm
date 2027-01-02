#![cfg(not(ripr_lib_test_skip = "app"))]
use super::super::repair_attempt::{
    REPAIR_ATTEMPT_SCHEMA_VERSION, RepairAttemptId, RepairAttemptState,
};
use super::*;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::TestGripEvidence;
use crate::domain::DiscriminatorShape;
use crate::domain::{Confidence, FixInstructionState, StageEvidence, StageState};
use std::collections::BTreeMap;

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

fn weakly_gripped_entry() -> ClassifiedSeam {
    weakly_gripped_entry_for_seam(boundary_seam())
}

fn proposed_readiness(
    proposal: crate::analysis::new_test_target::NewTestTargetProposal,
) -> RepairRouteReadiness {
    let mut readiness = repair_packet_eligibility(&weakly_gripped_entry()).readiness;
    readiness.target_selection = RepairTargetSelection::Proposed(proposal);
    readiness
}

fn proposal(identity: &str) -> crate::analysis::new_test_target::NewTestTargetProposal {
    use crate::analysis::new_test_target::{
        NewTestKind, NewTestProposalProvenance, NewTestTargetProposal,
    };
    NewTestTargetProposal {
        kind: NewTestKind::Integration,
        file: std::path::PathBuf::from("tests/discounted_total.rs"),
        owner: "pricing::discounted_total".to_string(),
        provenance: NewTestProposalProvenance::ProducerOwned,
        workspace_identity: identity.to_string(),
    }
}

fn entry_admitting(
    admitted: Option<crate::analysis::new_test_target::NewTestTargetProposal>,
) -> ClassifiedSeam {
    let mut entry = weakly_gripped_entry();
    entry.evidence.new_test_target =
        Some(crate::analysis::new_test_target::NewTestTargetAdmission {
            proposal: admitted,
            ..Default::default()
        });
    entry
}

fn names_nothing(identity: Result<String, String>) -> bool {
    identity.is_err()
}

/// #13203 A0: the identity is minted only from the producer's own admitted
/// proposal; a proposal without an identity, or one the seam's evidence does
/// not hold, names nothing and the start gate keeps refusing.
#[test]
fn a_proposal_names_the_workspace_only_when_the_evidence_admitted_it() {
    let named = proposal("ws:demo");
    let readiness = proposed_readiness(named.clone());
    assert_eq!(
        workspace_identity_for(&entry_admitting(Some(named.clone())), &readiness),
        Ok("ws:demo".to_string())
    );
    // The producer could not name the workspace.
    let unnamed = proposal("");
    assert!(names_nothing(workspace_identity_for(
        &entry_admitting(Some(unnamed.clone())),
        &proposed_readiness(unnamed)
    )));
    // The readiness proposal is not the one the evidence admitted.
    assert!(names_nothing(workspace_identity_for(
        &entry_admitting(None),
        &readiness
    )));
    assert!(names_nothing(workspace_identity_for(
        &entry_admitting(Some(proposal("ws:other"))),
        &readiness
    )));
    // No admission at all.
    assert!(names_nothing(workspace_identity_for(
        &weakly_gripped_entry(),
        &readiness
    )));
}

/// #13203 A0: the start gate's proposal refusal, called directly with a
/// hand-built `Proposed` readiness. Each defect names the same
/// route-not-ready refusal and text `check` compares against.
#[test]
fn a_proposal_start_is_refused_without_identity_or_edit_surface() {
    use super::super::task_first::RefusalKind;
    use super::super::task_first::{NO_TEST_TARGET_REASON, proposal_start_refusal};
    let refused = |entry: &ClassifiedSeam, readiness: &RepairRouteReadiness| {
        proposal_start_refusal(entry, readiness)
    };
    let expected = Some((
        RefusalKind::RouteNotReady,
        NO_TEST_TARGET_REASON.to_string(),
    ));
    // No workspace identity (the producer could not name it).
    let unnamed = proposal("");
    assert_eq!(
        refused(
            &entry_admitting(Some(unnamed.clone())),
            &proposed_readiness(unnamed)
        ),
        expected
    );
    // Identity mismatch: the evidence admitted a different proposal.
    assert_eq!(
        refused(
            &entry_admitting(Some(proposal("ws:other"))),
            &proposed_readiness(proposal("ws:demo"))
        ),
        expected
    );
    // Identity is named and admitted, but the packet's edit surface is
    // not the proposal's file, so no cage can be enforced.
    let named = proposal("ws:demo");
    let entry = entry_admitting(Some(named.clone()));
    assert!(!crate::output::agent_seam_packets::recommended_test_is_repair_edit_target(&entry));
    assert_eq!(refused(&entry, &proposed_readiness(named)), expected);
}

#[test]
fn parsed_match_arm_geometry_keeps_nested_ownership_and_head_ambiguity() -> Result<(), String> {
    use crate::analysis::{RaRustSyntaxAdapter, RustIndex, RustSyntaxAdapter};
    let path = Path::new("src/lib.rs");
    let source = "pub fn route(x: Option<Option<u8>>) -> u8 {\n    match x {\n        Some(inner) => match inner {\n            Some(v) =>\n                v,\n            _ => 0,\n        },\n        _ => 1,\n    }\n}\n";
    let facts = RaRustSyntaxAdapter.summarize_file(path, source)?;
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.clone());
    index.insert_file_only(path.to_path_buf(), facts);
    let candidates: Vec<_> =
        crate::analysis::inventory_seams_from_index(&[path.to_path_buf()], &index)
            .into_iter()
            .filter(|s| s.kind() == SeamKind::MatchArm)
            .map(weakly_gripped_entry_for_seam)
            .collect();
    assert_eq!(candidates.len(), 6, "two match heads and four actual arms");
    let gap = FindingCanonicalGap {
        id: "geometry-control".into(),
        language: "rust".into(),
        file: "src/lib.rs".into(),
        owner: "route".into(),
        behavior_kind: "match_arm".into(),
        probe_kind: "match_arm".into(),
        normalized_discriminator: String::new(),
    };
    let mut finding = producer_gap_finding("geometry", &gap.id, &gap.file, &gap.owner, "match_arm");
    finding.probe.family = crate::domain::ProbeFamily::MatchArm;
    for (line, anchor) in [(5, 4), (6, 6), (8, 8)] {
        finding.probe.location.line = line;
        let qualified: Vec<_> = candidates
            .iter()
            .filter(|entry| producer_candidate_qualifies(entry, &finding, &gap, &candidates))
            .map(|entry| entry.seam.display_line())
            .collect();
        assert_eq!(
            qualified,
            [anchor],
            "body line {line} must name only its innermost arm"
        );
    }
    // The nested `match` head is line-only on the outer arm's own line;
    // it remains an ambiguous same-kind claimant rather than fabricated precision.
    finding.probe.location.line = 3;
    assert!(!candidates.iter().any(|entry| producer_candidate_qualifies(
        entry,
        &finding,
        &gap,
        &candidates
    )));
    Ok(())
}

/// #7177: a weakly-gripped predicate boundary at `display_line`, the
/// twin-seam collision control: same file/owner/kind, different line.
fn twin_boundary_entry(display_line: usize) -> ClassifiedSeam {
    weakly_gripped_entry_for_seam(RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        display_line * 10,
        display_line,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    ))
}

/// #7179: a weakly-gripped predicate boundary carrying an explicit span.
pub(crate) fn spanned_twin_boundary_entry(
    byte_offset: usize,
    display_line: usize,
    span: crate::analysis::seams::SeamSpan,
) -> ClassifiedSeam {
    let mut entry = weakly_gripped_entry_for_seam(RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        byte_offset,
        display_line,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    ));
    entry.seam = entry.seam.with_span(span);
    entry
}

fn weakly_gripped_entry_for_seam(seam: RepoSeam) -> ClassifiedSeam {
    let seam_id = seam.id().clone();
    ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::No),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class: SeamGripClass::WeaklyGripped,
    }
}

/// #10702: the location-only join names a strongly gripped seam only when
/// it is the unique most-specific claimant; twins and unrelated seams do
/// not bind, so the caller keeps `NoBindingSeam`.
#[test]
fn location_join_names_only_a_unique_gripped_claimant() {
    let gripped = |offset: usize, line: usize| {
        let mut entry = spanned_twin_boundary_entry(
            offset,
            line,
            crate::analysis::seams::SeamSpan {
                start_line: line,
                end_line: line,
                start_column: 1,
                end_column: 10,
            },
        );
        entry.class = SeamGripClass::StronglyGripped;
        entry
    };
    let mut finding = producer_gap_finding(
        "finding:loc",
        "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate",
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    finding.probe.location.line = 88;

    let sole = gripped(10, 88);
    assert!(finding_names_seam_by_location(
        &finding,
        &sole,
        std::slice::from_ref(&sole)
    ));
    // An unrelated gripped seam elsewhere in the owner does not claim it.
    let other = gripped(20, 120);
    assert!(!finding_names_seam_by_location(
        &finding,
        &other,
        &[sole.clone(), other.clone()]
    ));
    // Two gripped seams with the identical span are an ambiguous collision:
    // neither is named.
    let twin = gripped(30, 88);
    let pair = [sole.clone(), twin.clone()];
    assert!(!finding_names_seam_by_location(&finding, &sole, &pair));
    assert!(!finding_names_seam_by_location(&finding, &twin, &pair));
}

/// #15157: same-line same-kind twins that no other seam nests inside are
/// the tie the check screen names; a lone claimant, an enclosing outer
/// seam, and a seam on another line are not part of it.
#[test]
fn same_line_twins_are_the_tied_seams_on_the_finding_line() {
    let span =
        |line: usize, start_column: usize, end_column: usize| crate::analysis::seams::SeamSpan {
            start_line: line,
            end_line: line,
            start_column,
            end_column,
        };
    let mut finding = producer_gap_finding(
        "finding:tie",
        "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate",
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    finding.probe.location.line = 88;
    let left = spanned_twin_boundary_entry(10, 88, span(88, 5, 15));
    let right = spanned_twin_boundary_entry(30, 88, span(88, 20, 30));
    let elsewhere = spanned_twin_boundary_entry(60, 120, span(120, 5, 15));

    let pair = [left.clone(), right.clone(), elsewhere.clone()];
    let tied: Vec<_> = seams_tied_on_finding_line(&finding, &pair)
        .into_iter()
        .map(|entry| entry.seam.id().clone())
        .collect();
    assert_eq!(tied, vec![left.seam.id().clone(), right.seam.id().clone()]);
    // The tie is exactly the binding refusal: neither twin binds.
    assert!(!finding_names_seam_by_location(&finding, &left, &pair));

    // A lone claimant binds, so it is no tie.
    let sole = [left.clone(), elsewhere.clone()];
    assert!(seams_tied_on_finding_line(&finding, &sole).is_empty());
    assert!(finding_names_seam_by_location(&finding, &left, &sole));

    // An outer seam enclosing one claimant is not a separate tied spot.
    let outer = spanned_twin_boundary_entry(5, 88, span(88, 1, 40));
    let nested = [outer.clone(), left.clone()];
    assert!(seams_tied_on_finding_line(&finding, &nested).is_empty());

    // An outer seam enclosing one claimant beside a disjoint claimant
    // (`f(|d| d == x) == 0 ... g() == 1` on one line): the outer drops out
    // and the two minimal seams tie.
    let outer_left = spanned_twin_boundary_entry(5, 88, span(88, 1, 16));
    let three = [outer_left.clone(), left.clone(), right.clone()];
    let tied: Vec<_> = seams_tied_on_finding_line(&finding, &three)
        .into_iter()
        .map(|entry| entry.seam.id().clone())
        .collect();
    assert_eq!(tied, vec![left.seam.id().clone(), right.seam.id().clone()]);
    assert!(!finding_names_seam_by_location(&finding, &left, &three));

    // A seam without a span encloses nothing, so it ties with a spanned
    // claimant, matching the join's refusal to bind either.
    let mut spanless = spanned_twin_boundary_entry(50, 88, span(88, 40, 50));
    spanless.seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        50,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let mixed = [left.clone(), spanless.clone()];
    assert_eq!(seams_tied_on_finding_line(&finding, &mixed).len(), 2);
    assert!(!finding_names_seam_by_location(&finding, &left, &mixed));
    assert!(!finding_names_seam_by_location(&finding, &spanless, &mixed));

    // A finding on another line ties nothing.
    finding.probe.location.line = 89;
    assert!(seams_tied_on_finding_line(&finding, &pair).is_empty());
}

/// The rendered packet envelope for this seam: `packets` names the seam,
/// so the canonical packet family projects as current.
fn packet_for(entry: &ClassifiedSeam) -> String {
    format!(
        r#"{{"schema_version":"0.5","packets":[{{"seam_id":"{}"}}]}}"#,
        entry.seam.id().as_str()
    )
}

fn facts_for<'a>(entry: &'a ClassifiedSeam, packet_json: &'a str) -> SeamCardFacts<'a> {
    SeamCardFacts {
        entry,
        witness: None,
        finding_id: None,
        finding_gap_id: None,
        unreferenced_new_function: false,
        attempt: None,
        packet_json,
        repository_head: "abc123",
        workspace_identity: "workspace:demo",
        currentness: RepairCardSnapshotCurrentness::Current,
        next_command: None,
        analysis_base: None,
    }
}

/// A repair-ready seam whose weak related test lives in the seam's own
/// file, whose one governed inline module the InlineUnit producer
/// recorded (#5210): the card's allowed file is the production file.
fn own_file_inline_entry() -> ClassifiedSeam {
    use crate::analysis::test_grip_evidence::{
        RelatedTestGrip, RelationConfidence, RelationReason, TestTargetEvidence,
    };
    use crate::domain::{
        FlowSinkFact, FlowSinkKind, MissingDiscriminatorFact, OracleKind, OracleStrength,
        ValueContext, ValueFact,
    };
    let mut entry = weakly_gripped_entry();
    entry.evidence.discriminate = stage(StageState::Weak);
    entry.evidence.observed_values = vec![
        ValueFact {
            line: 120,
            text: "discounted_total(50, 100)".to_string(),
            value: "50".to_string(),
            context: ValueContext::FunctionArgument,
        }
        .into(),
    ];
    entry.evidence.missing_discriminators = vec![MissingDiscriminatorFact {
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
    }];
    entry.evidence.related_tests = vec![std::sync::Arc::new(RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: "below_threshold_has_no_discount".to_string(),
        file: std::path::PathBuf::from("src/pricing.rs"),
        line: 120,
        test_target: Some(TestTargetEvidence::fixture(
            "below_threshold_has_no_discount",
            Path::new("src/pricing.rs"),
            120,
        )),
        oracle_kind: OracleKind::BroadError,
        oracle_strength: OracleStrength::Weak,
        evidence_summary: "broad assertion".to_string(),
        relation_reason: RelationReason::DirectOwnerCall,
        relation_confidence: RelationConfidence::High,
    })];
    entry.evidence.new_test_target =
        Some(crate::analysis::new_test_target::NewTestTargetAdmission {
            owner_inline_region: Some(
                crate::analysis::new_test_target::InlineTestRegionAuthority {
                    file: std::path::PathBuf::from("src/pricing.rs"),
                    module_name: "tests".to_string(),
                    parent_modules: Vec::new(),
                    body_start: 0,
                    close_brace_start: 0,
                    source_digest: String::new(),
                },
            ),
            ..Default::default()
        });
    entry
}

/// #8638: the card's `subject.canonical_gap_id` is the bound finding's own
/// gap id (never re-minted from the seam), fails closed to null when no
/// finding binds, and the content hash rides additively as
/// `seam_content_gap_id`.
#[test]
fn card_subject_reports_the_bound_finding_gap_id_and_keeps_the_hash_additive() -> Result<(), String>
{
    let entry = own_file_inline_entry();
    let packet = packet_for(&entry);
    let hash = crate::analysis::canonical_gap::canonical_gap_identity(&entry)
        .ok_or_else(|| "fixture seam must carry a canonical gap identity".to_string())?
        .id;
    let finding_gap =
        "gap:rust:src/pricing.rs:pricing::score:predicate_boundary:predicate:let_amount>=limit";
    let mut facts = facts_for(&entry, &packet);
    facts.finding_gap_id = Some(finding_gap);
    let card = assemble_repair_card(&facts)?;
    if card.subject.canonical_gap_id.as_deref() != Some(finding_gap) {
        return Err(format!(
            "card did not report the bound finding's id: {:?}",
            card.subject.canonical_gap_id
        ));
    }
    if card.subject.seam_content_gap_id.as_deref() != Some(hash.as_str()) {
        return Err("the content hash was not kept additively".to_string());
    }
    let unbound = assemble_repair_card(&facts_for(&entry, &packet))?;
    if unbound.subject.canonical_gap_id.is_some() {
        return Err("an unbound seam must fail closed to a null gap id".to_string());
    }
    Ok(())
}

/// Devin 4179587247: a compact card that allows a production file must
/// carry the inline-module confinement in its stop conditions, in the
/// packet's own words, so the handoff is safe without the packet.
#[test]
fn inline_repair_card_stop_conditions_name_the_module_confinement() -> Result<(), String> {
    let entry = own_file_inline_entry();
    let packet = packet_for(&entry);
    let card = assemble_repair_card(&facts_for(&entry, &packet))?;
    if card.allowed_files != vec!["src/pricing.rs".to_string()] {
        return Err(format!(
            "fixture must allow the production file, got {:?}",
            card.allowed_files
        ));
    }
    let confinement = crate::output::agent_seam_packets::inline_test_module_edit_statement(
        "src/pricing.rs",
        "tests",
    );
    if !card.stop_conditions.contains(&confinement) {
        return Err(format!(
            "stop conditions omit the module confinement: {:?}",
            card.stop_conditions
        ));
    }
    // A test-surface card states no module confinement.
    let mut under_tests = own_file_inline_entry();
    for test in &mut under_tests.evidence.related_tests {
        let test = std::sync::Arc::make_mut(test);
        test.file = std::path::PathBuf::from("tests/pricing.rs");
        test.test_target = Some(
            crate::analysis::test_grip_evidence::TestTargetEvidence::fixture(
                "below_threshold_has_no_discount",
                Path::new("tests/pricing.rs"),
                120,
            ),
        );
    }
    let card = assemble_repair_card(&facts_for(&under_tests, &packet))?;
    if card.allowed_files != vec!["tests/pricing.rs".to_string()]
        || card
            .stop_conditions
            .iter()
            .any(|condition| condition.contains("#[cfg(test)] mod"))
    {
        return Err(format!(
            "a test-surface card must not be module-confined: {:?} {:?}",
            card.allowed_files, card.stop_conditions
        ));
    }
    Ok(())
}

#[test]
fn repair_card_assembly_projects_every_family_with_packet_route() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let packet = packet_for(&entry);
    let card = assemble_repair_card(&facts_for(&entry, &packet))?;
    if card.schema_version != crate::domain::REPAIR_CARD_SCHEMA_VERSION {
        return Err("card does not name the repair card schema".to_string());
    }
    if card.subject.seam_id != entry.seam.id().as_str() {
        return Err("card subject does not name the seam".to_string());
    }
    if card.detail_references.len() != 9 {
        return Err(format!(
            "expected nine detail references, got {}",
            card.detail_references.len()
        ));
    }
    let packet_ref = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::CanonicalPacket)
        .ok_or_else(|| "canonical packet reference missing".to_string())?;
    if packet_ref.state != crate::domain::RepairCardDetailState::Current
        || !packet_ref
            .route
            .as_deref()
            .is_some_and(|route| route.contains("ripr agent packet --seam-id"))
    {
        return Err("canonical packet must ride behind the packet route".to_string());
    }
    for family in [
        RepairCardDetailFamily::FixInstruction,
        RepairCardDetailFamily::WitnessStageEvidence,
        RepairCardDetailFamily::LimitationDetail,
    ] {
        let reference = card
            .detail_references
            .iter()
            .find(|reference| reference.family == family)
            .ok_or_else(|| format!("reference missing for {family:?}"))?;
        if reference.state != crate::domain::RepairCardDetailState::Unavailable
            || reference
                .unavailable_reason
                .as_deref()
                .is_none_or(str::is_empty)
        {
            return Err(format!(
                "{family:?} must record an exact unavailable reason"
            ));
        }
    }
    Ok(())
}

#[test]
fn card_names_the_contents_check_only_for_a_ready_headline_push() -> Result<(), String> {
    // #12711: the card (the repair brief and hover read it) suggests the
    // contents check for a ready push, and not once the class parks it.
    const SUGGESTION: &str = "an exact check of the full contents of `buf`";
    for (class, wanted) in [
        (SeamGripClass::WeaklyGripped, true),
        (SeamGripClass::Suppressed, false),
        (SeamGripClass::Intentional, false),
        (SeamGripClass::StronglyGripped, false),
    ] {
        let entry = crate::analysis::repair_route::marked_push_seam_for_tests(class);
        let packet = packet_for(&entry);
        let card = assemble_repair_card(&facts_for(&entry, &packet))?;
        let named = card
            .assertion_goal_detail
            .as_deref()
            .is_some_and(|detail| detail.contains(SUGGESTION));
        if named != wanted {
            return Err(format!(
                "{class:?}: card names the contents check {named}, want {wanted}: {:?}",
                card.assertion_goal_detail
            ));
        }
    }
    Ok(())
}

#[test]
fn card_assertion_matches_the_seam_producer_when_the_witness_has_none() -> Result<(), String> {
    let entry = own_file_inline_entry();
    let packet = packet_for(&entry);
    let facts = facts_for(&entry, &packet);
    if facts.witness.is_some() {
        return Err("fixture must exercise a card with no witness".to_string());
    }
    let expected = suggested_assertion_for_classified_seam(&entry)
        .ok_or_else(|| "fixture seam must have a seam-producer assertion".to_string())?;
    let card = assemble_repair_card(&facts)?;
    if card.assertion_goal_detail.as_deref() != Some(expected.as_str()) {
        return Err(format!(
            "card assertion {:?} disagrees with the seam producer {expected:?}",
            card.assertion_goal_detail
        ));
    }
    if !card.instruction.has_suggested_assertion {
        return Err("card must report the seam producer's assertion".to_string());
    }
    Ok(())
}

#[test]
fn repair_card_assembly_preserves_static_limitations_without_cage_admission() -> Result<(), String>
{
    let entry = weakly_gripped_entry();
    let readiness = repair_packet_eligibility(&entry).readiness;
    assert!(!readiness.is_repair_ready());
    assert!(!readiness.missing_evidence.is_empty());
    let packet = packet_for(&entry);
    assert_eq!(
        super::super::repair_attempt::edit_cage_policy_from_packet(
            &packet,
            entry.seam.id().as_str()
        )
        .err()
        .as_deref(),
        Some("repair packet is missing allowed_edit_surface")
    );
    let card = assemble_repair_card(&facts_for(&entry, &packet))?;
    assert!(!card.readiness.repair_ready);
    assert_eq!(card.readiness.missing_evidence, readiness.missing_evidence);
    assert!(card.exact_blocker.is_none());
    assert!(card.next_action.is_none());
    Ok(())
}

#[test]
fn repair_card_assembly_omits_next_action_when_route_gate_is_closed() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let command =
        agent_inspection_command_spec(AgentArtifactRoute::Packet, "src", entry.seam.id().as_str());
    let packet = packet_for(&entry);
    let mut facts = facts_for(&entry, &packet);
    facts.next_command = Some(command);
    let card = assemble_repair_card(&facts)?;
    if card.next_action.is_some() {
        return Err(
            "a card without witness instruction must not present a next action".to_string(),
        );
    }
    if card.instruction.state != FixInstructionState::Unavailable {
        return Err("missing witness must project an unavailable instruction".to_string());
    }
    Ok(())
}

/// #15926: the unreferenced-function fact admits the seam's own flip, never
/// more. A seam that fails the repair-packet flip keeps the witness-derived
/// (here unavailable) instruction and offers no next action.
#[test]
fn an_unreferenced_function_fact_does_not_open_a_seam_that_fails_the_flip() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    if repair_packet_eligibility(&entry).ineligibility.is_none() {
        return Err("fixture: the seam must fail the repair-packet flip".to_string());
    }
    let command =
        agent_inspection_command_spec(AgentArtifactRoute::Packet, "src", entry.seam.id().as_str());
    let packet = packet_for(&entry);
    let mut facts = facts_for(&entry, &packet);
    facts.next_command = Some(command);
    facts.unreferenced_new_function = true;
    let card = assemble_repair_card(&facts)?;
    if card.instruction.state != FixInstructionState::Unavailable {
        return Err(format!(
            "a seam failing the flip must keep its instruction: {:?}",
            card.instruction.state
        ));
    }
    if card.next_action.is_some() {
        return Err("a seam failing the flip must offer no next action".to_string());
    }
    Ok(())
}

#[test]
fn repair_card_assembly_stays_within_the_default_bounds() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let packet = packet_for(&entry);
    let card = assemble_repair_card(&facts_for(&entry, &packet))?;
    if card.detail_references.len() > crate::domain::DEFAULT_REPAIR_CARD_MAX_DETAIL_ITEMS {
        return Err("card exceeded the default item bound".to_string());
    }
    if card.detail_summary.selected_bytes > crate::domain::DEFAULT_REPAIR_CARD_MAX_SERIALIZED_BYTES
    {
        return Err("card exceeded the default byte bound".to_string());
    }
    Ok(())
}

#[test]
fn gap_names_seam_requires_owner_match() -> Result<(), String> {
    let gap = FindingCanonicalGap {
        id: "gap-1".to_string(),
        language: "rust".to_string(),
        file: "src/pricing.rs".to_string(),
        owner: "pricing::discounted_total".to_string(),
        behavior_kind: "predicate_boundary".to_string(),
        probe_kind: "predicate_boundary".to_string(),
        normalized_discriminator: "amount >= discount_threshold".to_string(),
    };
    if !gap_names_seam(&gap, "gap-1", "pricing::discounted_total") {
        return Err("the seam's own owner must name the seam".to_string());
    }
    if gap_names_seam(&gap, "gap-1", "pricing::other_total") {
        return Err("a gap id shared with another owner must not name the seam".to_string());
    }
    Ok(())
}

/// #7162: the producer-structured join names a seam by stable file, owner,
/// and probe family — never by id-string equality across the two schemes.
/// A live rust-index owner (`{file}::{qualified}`) and a bare hand-built
/// owner both match; a sibling owner, a foreign file, a foreign probe
/// family, and a partial file-segment prefix never do. #7177: the probe
/// line must fall on the seam — inside its span when recorded, else
/// exactly its display line — so twin seams split by line.
#[test]
fn producer_gap_names_seam_by_file_owner_and_kind() -> Result<(), String> {
    fn gap_for(file: &str, owner: &str, probe_kind: &str) -> FindingCanonicalGap {
        FindingCanonicalGap {
            id: format!(
                "gap:rust:{file}:{owner}:predicate_boundary:{probe_kind}:amount==discount_threshold"
            ),
            language: "rust".to_string(),
            file: file.to_string(),
            owner: owner.to_string(),
            behavior_kind: "predicate_boundary".to_string(),
            probe_kind: probe_kind.to_string(),
            normalized_discriminator: "amount==discount_threshold".to_string(),
        }
    }
    fn seam_for(file: &str, owner: &str) -> RepoSeam {
        RepoSeam::new(
            file,
            owner,
            SeamKind::PredicateBoundary,
            42,
            88,
            "amount > discount_threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "amount > discount_threshold".to_string(),
            },
            ExpectedSink::ReturnValue,
        )
    }
    let gap = gap_for("src/lib.rs", "discounted_total", "predicate");
    // The live shape: the seam carries the rust-index symbol id while the
    // gap carries the qualified tail the producer stripped at mint time.
    if !producer_gap_names_seam(
        &gap,
        &seam_for("src/lib.rs", "src/lib.rs::discounted_total"),
        88,
    ) {
        return Err("a live-shaped producer gap must name its seam".to_string());
    }
    // The hand-built shape: a bare owner on the same file still matches.
    if !producer_gap_names_seam(&gap, &seam_for("src/lib.rs", "discounted_total"), 88) {
        return Err("a bare owner on the same file must name its seam".to_string());
    }
    // Every discriminating axis refuses on its own.
    for (name, gap, seam) in [
        (
            "sibling owner",
            gap_for("src/lib.rs", "other_total", "predicate"),
            seam_for("src/lib.rs", "src/lib.rs::discounted_total"),
        ),
        (
            "foreign file",
            gap_for("src/other.rs", "discounted_total", "predicate"),
            seam_for("src/lib.rs", "src/lib.rs::discounted_total"),
        ),
        (
            "foreign probe family",
            gap_for("src/lib.rs", "discounted_total", "return_value"),
            seam_for("src/lib.rs", "src/lib.rs::discounted_total"),
        ),
        (
            "unmapped probe family",
            gap_for("src/lib.rs", "discounted_total", "static_unknown"),
            seam_for("src/lib.rs", "src/lib.rs::discounted_total"),
        ),
        // An owner that starts with the file text but is not
        // segment-qualified by it must not strip as a prefix.
        (
            "partial file segment",
            gap_for("src/lib.rs", "discounted_total", "predicate"),
            seam_for("src/lib.rs", "src/lib.rs2::discounted_total"),
        ),
    ] {
        if producer_gap_names_seam(&gap, &seam, 88) {
            return Err(format!("a {name} must not name the seam"));
        }
    }
    // The line axis refuses on its own (#7177): an off-line probe and
    // an unplaced probe never name the seam.
    for (name, probe_line) in [("off-line probe", 7), ("unplaced probe", 0)] {
        if producer_gap_names_seam(
            &gap,
            &seam_for("src/lib.rs", "src/lib.rs::discounted_total"),
            probe_line,
        ) {
            return Err(format!("a {name} must not name the seam"));
        }
    }
    // A recorded span contains by range: both edges bind, both neighbors
    // refuse — even though neither equals the display line.
    let spanned = seam_for("src/lib.rs", "src/lib.rs::discounted_total").with_span(
        crate::analysis::seams::SeamSpan {
            start_line: 10,
            start_column: 1,
            end_line: 14,
            end_column: 2,
        },
    );
    for probe_line in [10, 14] {
        if !producer_gap_names_seam(&gap, &spanned, probe_line) {
            return Err(format!("a span edge line {probe_line} must name the seam"));
        }
    }
    for probe_line in [9, 15] {
        if producer_gap_names_seam(&gap, &spanned, probe_line) {
            return Err(format!(
                "a span neighbor line {probe_line} must not name the seam"
            ));
        }
    }
    Ok(())
}

/// #5268: the Rust producer now populates canonical gaps on diff
/// findings, but a producer gap id (`gap:rust:...`) is a different
/// identity scheme from the repo seam's content-hashed canonical gap id,
/// so a populated finding must still not be credited as this seam's
/// witness — the id match alone would bind a diff finding to a seam it
/// did not come from.
#[test]
fn rust_producer_gap_does_not_bind_a_seam_witness_by_id_coincidence() -> Result<(), String> {
    use crate::domain::{
        ActivationEvidence, DeltaKind, ExposureClass, OracleKind, OracleStrength, Probe,
        ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation, SymbolId,
    };
    let entry = weakly_gripped_entry();
    let seam_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&entry)
        .ok_or_else(|| "the weakly gripped seam must carry a canonical gap identity".to_string())?
        .id;
    // Weakly exposed with an oracle row, so a (wrong) id match would
    // actually produce a witness and fail this control.
    let finding = crate::domain::Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib.rs:predicate:4036edfa".to_string(),
        canonical_gap: Some(FindingCanonicalGap {
            id: "gap:rust:src/lib.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold"
                .to_string(),
            language: "rust".to_string(),
            file: "src/lib.rs".to_string(),
            owner: "pricing::discounted_total".to_string(),
            behavior_kind: "predicate_boundary".to_string(),
            probe_kind: "predicate".to_string(),
            normalized_discriminator: "amount==discount_threshold".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib.rs:predicate:4036edfa".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 5),
            owner: Some(SymbolId("src/lib.rs::pricing::discounted_total".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "if amount >= discount_threshold {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes),
            infect: stage(StageState::Weak),
            propagate: stage(StageState::Yes),
            reveal: RevealEvidence {
                observe: stage(StageState::Yes),
                discriminate: stage(StageState::Weak),
            },
        },
        confidence: 0.5,
        evidence: Vec::new(),
        missing: vec!["Missing check value: amount == discount_threshold".to_string()],
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: Some(1),
        related_tests: vec![RelatedTest {
            name: "below_threshold_has_no_discount".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 2,
            oracle: Some("assert_eq!(discounted_total(50, 100), 50)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: None,
        language: Some(crate::domain::LanguageId::Rust),
        language_status: None,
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
    };
    if witness_from_findings(
        std::slice::from_ref(&finding),
        &entry,
        Some(&seam_gap_id),
        &[],
    )
    .is_some()
    {
        return Err(format!(
            "a producer-gap finding must not bind as the seam witness for gap id {seam_gap_id}"
        ));
    }
    Ok(())
}

/// One weakly-exposed producer-gap finding with an oracle row, so a bound
/// witness is observable and a wrong bind would fail its test. The gap id
/// is caller-chosen: producer-shaped ids exercise the structured branch,
/// the seam's own content-hash id the legacy branch.
pub(crate) fn producer_gap_finding(
    id: &str,
    gap_id: &str,
    file: &str,
    owner: &str,
    probe_kind: &str,
) -> crate::domain::Finding {
    use crate::domain::{
        ActivationEvidence, DeltaKind, ExposureClass, Finding, OracleKind, OracleStrength, Probe,
        ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    };
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: id.to_string(),
        canonical_gap: Some(FindingCanonicalGap {
            id: gap_id.to_string(),
            language: "rust".to_string(),
            file: file.to_string(),
            owner: owner.to_string(),
            behavior_kind: "predicate_boundary".to_string(),
            probe_kind: probe_kind.to_string(),
            normalized_discriminator: "amount==discount_threshold".to_string(),
        }),
        probe: Probe {
            before_condition: None,
            id: ProbeId(id.to_string()),
            location: SourceLocation::new(file, 2, 5),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: None,
            expression: "amount > discount_threshold".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::WeaklyExposed,
        ripr: RiprEvidence {
            reach: stage(StageState::Yes),
            infect: stage(StageState::Weak),
            propagate: stage(StageState::Yes),
            reveal: RevealEvidence {
                observe: stage(StageState::Yes),
                discriminate: stage(StageState::Weak),
            },
        },
        confidence: 0.5,
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: Some(1),
        related_tests: vec![RelatedTest {
            name: "exact_boundary_gets_the_discount".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            oracle: Some("assert_eq!(discounted_total(100, 100), 90)".to_string()),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            relation_reason: None,
            relation_confidence: None,
            miss: None,
            miss_support: None,
            role: crate::domain::RelatedTestRole::Contributing,
        }],
        recommended_next_step: None,
        language: Some(crate::domain::LanguageId::Rust),
        language_status: None,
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

/// #7162: a produced finding whose gap structurally names the seam binds
/// as its witness — the producer id scheme is the join key the
/// content-hash branch can never match. Two findings sharing the shape
/// stay ambiguous and bind nothing, and a content-hash match still ends
/// the search first.
#[test]
fn producer_gap_finding_binds_the_seam_witness_when_unique() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let seam_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&entry)
        .ok_or_else(|| "the weakly gripped seam must carry a canonical gap identity".to_string())?
        .id;
    let producer_id = "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold";
    if producer_id == seam_gap_id {
        return Err("the producer id must differ from the content-hash id".to_string());
    }
    let mut finding = producer_gap_finding(
        "finding:producer:1",
        producer_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    // #7177: the probe line must fall on the seam (display line 88).
    finding.probe.location.line = entry.seam.display_line();
    let (bound_id, _) = witness_from_findings(
        std::slice::from_ref(&finding),
        &entry,
        Some(&seam_gap_id),
        &[],
    )
    .ok_or_else(|| "a uniquely matching producer finding must bind".to_string())?;
    if bound_id != "finding:producer:1" {
        return Err(format!("bound the wrong finding: {bound_id}"));
    }
    // A sibling finding sharing the shape makes the match ambiguous: no
    // witness rather than another seam's instruction.
    let mut twin = producer_gap_finding(
        "finding:producer:2",
        producer_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    twin.probe.location.line = entry.seam.display_line();
    if witness_from_findings(&[finding, twin], &entry, Some(&seam_gap_id), &[]).is_some() {
        return Err("ambiguous producer matches must bind no witness".to_string());
    }
    Ok(())
}

/// #7162 + #5268: a producer gap id shared with a sibling owner never
/// credits this seam — even when the file and probe family both match.
#[test]
fn producer_gap_with_sibling_owner_binds_no_witness() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let seam_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&entry)
        .ok_or_else(|| "the weakly gripped seam must carry a canonical gap identity".to_string())?
        .id;
    let finding = producer_gap_finding(
        "finding:sibling:1",
        "gap:rust:src/pricing.rs:pricing::other_total:predicate_boundary:predicate:amount==discount_threshold",
        "src/pricing.rs",
        "pricing::other_total",
        "predicate",
    );
    if witness_from_findings(
        std::slice::from_ref(&finding),
        &entry,
        Some(&seam_gap_id),
        &[],
    )
    .is_some()
    {
        return Err("a sibling owner's producer gap must not bind".to_string());
    }
    Ok(())
}

/// #7177: twin-seam collision — two headline predicate boundaries in one
/// function (same file/owner/kind, different lines) with one producer
/// finding at the second boundary's line: only that seam binds, never
/// the twin.
#[test]
fn producer_finding_binds_only_the_twin_seam_at_its_line() -> Result<(), String> {
    let first = twin_boundary_entry(7);
    let second = twin_boundary_entry(12);
    let candidates = [first.clone(), second.clone()];
    let first_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&first)
        .ok_or_else(|| "the first twin must carry a canonical gap identity".to_string())?
        .id;
    let second_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&second)
        .ok_or_else(|| "the second twin must carry a canonical gap identity".to_string())?
        .id;
    let producer_id = "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold";
    if producer_id == first_gap_id || producer_id == second_gap_id {
        return Err("the producer id must differ from both content-hash ids".to_string());
    }
    let mut finding = producer_gap_finding(
        "finding:twin:1",
        producer_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    finding.probe.location.line = 12;
    if witness_from_findings(
        std::slice::from_ref(&finding),
        &second,
        Some(&second_gap_id),
        &candidates,
    )
    .is_none()
    {
        return Err("the seam at the finding line must bind".to_string());
    }
    if witness_from_findings(
        std::slice::from_ref(&finding),
        &first,
        Some(&first_gap_id),
        &candidates,
    )
    .is_some()
    {
        return Err("the twin seam off the finding line must not bind".to_string());
    }
    Ok(())
}

/// #7179: nested-span collision — two headline predicate boundaries in one
/// function (same file/owner/kind) where an outer span strictly encloses an
/// inner span (e.g. `(a > 10) == flag` lines 2..4 vs `a > 10` line 2..2).
/// A finding at the inner comparison's line binds the inner seam only and
/// never the outer seam. A finding on an outer-only line binds the outer
/// seam. Competing minimal claimants (same-point twins with identical spans
/// or spanless twins at the same line) refuse to bind (ambiguous tie).
#[test]
fn producer_finding_binds_only_the_inner_seam_when_nested() -> Result<(), String> {
    let outer_span = crate::analysis::seams::SeamSpan {
        start_line: 2,
        start_column: 1,
        end_line: 4,
        end_column: 10,
    };
    let inner_span = crate::analysis::seams::SeamSpan {
        start_line: 2,
        start_column: 5,
        end_line: 2,
        end_column: 11,
    };
    let outer = spanned_twin_boundary_entry(20, 2, outer_span);
    let inner = spanned_twin_boundary_entry(24, 2, inner_span);
    let candidates = [outer.clone(), inner.clone()];

    let outer_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&outer)
        .ok_or_else(|| "outer seam must carry a canonical gap identity".to_string())?
        .id;
    let inner_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&inner)
        .ok_or_else(|| "inner seam must carry a canonical gap identity".to_string())?
        .id;
    let producer_id = "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold";

    // Finding at line 2 falls in both spans; inner is strictly more specific,
    // so inner binds and outer refuses.
    let mut inner_finding = producer_gap_finding(
        "finding:nested:inner",
        producer_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    inner_finding.probe.location.line = 2;

    let inner_bound = witness_from_findings(
        std::slice::from_ref(&inner_finding),
        &inner,
        Some(&inner_gap_id),
        &candidates,
    );
    if inner_bound.is_none() {
        return Err("the inner seam must bind the finding on its span".to_string());
    }

    let outer_bound = witness_from_findings(
        std::slice::from_ref(&inner_finding),
        &outer,
        Some(&outer_gap_id),
        &candidates,
    );
    if outer_bound.is_some() {
        return Err("the outer seam must not bind the inner finding's witness".to_string());
    }

    // Finding at line 4 falls only in the outer span; outer binds, inner refuses.
    let mut outer_finding = producer_gap_finding(
        "finding:nested:outer",
        producer_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    outer_finding.probe.location.line = 4;

    if witness_from_findings(
        std::slice::from_ref(&outer_finding),
        &outer,
        Some(&outer_gap_id),
        &candidates,
    )
    .is_none()
    {
        return Err("the outer seam must bind the finding on its outer line".to_string());
    }
    if witness_from_findings(
        std::slice::from_ref(&outer_finding),
        &inner,
        Some(&inner_gap_id),
        &candidates,
    )
    .is_some()
    {
        return Err("the inner seam must not bind a finding outside its span".to_string());
    }

    // Competing minimal claimants: same-point twins with identical spans refuse.
    let twin1 = spanned_twin_boundary_entry(
        120,
        12,
        crate::analysis::seams::SeamSpan {
            start_line: 12,
            start_column: 1,
            end_line: 12,
            end_column: 20,
        },
    );
    let twin2 = spanned_twin_boundary_entry(
        125,
        12,
        crate::analysis::seams::SeamSpan {
            start_line: 12,
            start_column: 1,
            end_line: 12,
            end_column: 20,
        },
    );
    let twin1_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&twin1)
        .ok_or_else(|| "twin1 must carry a canonical gap identity".to_string())?
        .id;
    let mut twin_finding = producer_gap_finding(
        "finding:twin:12",
        producer_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    twin_finding.probe.location.line = 12;
    let identical_candidates = [twin1.clone(), twin2.clone()];

    if witness_from_findings(
        std::slice::from_ref(&twin_finding),
        &twin1,
        Some(&twin1_gap_id),
        &identical_candidates,
    )
    .is_some()
    {
        return Err("identical-span twins must refuse as ambiguous".to_string());
    }

    // Competing minimal claimants: spanless twins at the same line refuse.
    let spanless1 = weakly_gripped_entry_for_seam(RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        120,
        12,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    ));
    let spanless2 = weakly_gripped_entry_for_seam(RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        125,
        12,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    ));
    let spanless_candidates = [spanless1.clone(), spanless2.clone()];
    let spanless1_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&spanless1)
        .ok_or_else(|| "spanless1 must carry a canonical gap identity".to_string())?
        .id;
    if witness_from_findings(
        std::slice::from_ref(&twin_finding),
        &spanless1,
        Some(&spanless1_gap_id),
        &spanless_candidates,
    )
    .is_some()
    {
        return Err("spanless twins at the same line must refuse as ambiguous".to_string());
    }

    Ok(())
}

/// #7162: branch order — a content-hash match ends the search even when a
/// producer-structured match also exists.
#[test]
fn content_hash_match_wins_over_producer_match() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let seam_gap_id = crate::analysis::canonical_gap::canonical_gap_identity(&entry)
        .ok_or_else(|| "the weakly gripped seam must carry a canonical gap identity".to_string())?
        .id;
    let legacy = producer_gap_finding(
        "finding:legacy:1",
        &seam_gap_id,
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    let produced = producer_gap_finding(
        "finding:producer:1",
        "gap:rust:src/pricing.rs:pricing::discounted_total:predicate_boundary:predicate:amount==discount_threshold",
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    let (bound_id, _) = witness_from_findings(&[produced, legacy], &entry, Some(&seam_gap_id), &[])
        .ok_or_else(|| "a content-hash match must bind".to_string())?;
    if bound_id != "finding:legacy:1" {
        return Err(format!("the legacy match must win, bound {bound_id}"));
    }
    Ok(())
}

/// Finding ids embed the raw file path. A path with a space, apostrophe
/// and `;` must reach the pasted `ripr explain` route as one argument,
/// never splitting or running its tail as a second command.
#[test]
fn fix_instruction_route_quotes_a_path_bearing_finding_id() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let packet = packet_for(&entry);
    let witness = super::super::repair_card_usability::measurement_witness();
    let finding_id = "probe:src/it's;x rm.rs:2:predicate";
    let mut facts = facts_for(&entry, &packet);
    facts.witness = Some(&witness);
    facts.finding_id = Some(finding_id);
    let card = assemble_repair_card(&facts)?;
    let route = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::FixInstruction)
        .and_then(|reference| reference.route.as_deref())
        .ok_or_else(|| "fix instruction route missing".to_string())?;
    // Host-aware quoting (#7729): the route quotes the finding id in the
    // running host's shell form.
    let expected = format!("ripr explain {}", shell_arg(finding_id));
    if route != expected {
        return Err(format!("expected `{expected}`, got `{route}`"));
    }
    Ok(())
}

/// #16981: a card bound from an analysis against an explicit base names
/// that base on its `ripr explain` and `ripr check` detail routes, quoted
/// like every printed drill-in, so a checkout with no default base (a
/// `trunk`-only repository) can run them. A default-base card keeps the
/// short routes, and the base never changes card identity.
#[test]
fn detail_routes_carry_an_explicit_analysis_base() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let packet = packet_for(&entry);
    let witness = super::super::repair_card_usability::measurement_witness();
    let finding_id = "probe:src_lib.rs:predicate:22ee76f4";
    let routes =
        |base: Option<&str>| -> Result<(Vec<(RepairCardDetailFamily, String)>, String), String> {
            let mut facts = facts_for(&entry, &packet);
            facts.witness = Some(&witness);
            facts.finding_id = Some(finding_id);
            facts.analysis_base = base;
            let card = assemble_repair_card(&facts)?;
            let routes = card
                .detail_references
                .iter()
                .filter_map(|reference| {
                    reference
                        .route
                        .as_ref()
                        .map(|route| (reference.family, route.clone()))
                })
                .collect();
            Ok((routes, card.repair_card_id.clone()))
        };
    let route_of = |routes: &[(RepairCardDetailFamily, String)], family: RepairCardDetailFamily| {
        routes
            .iter()
            .find(|(candidate, _)| *candidate == family)
            .map(|(_, route)| route.clone())
            .ok_or_else(|| format!("{family:?} route missing: {routes:?}"))
    };

    let (named, named_id) = routes(Some("trunk"))?;
    assert_eq!(
        route_of(&named, RepairCardDetailFamily::FixInstruction)?,
        format!("ripr explain --base trunk {finding_id}")
    );
    assert_eq!(
        route_of(&named, RepairCardDetailFamily::LimitationDetail)?,
        format!("ripr explain --base trunk {finding_id}")
    );
    assert_eq!(
        route_of(&named, RepairCardDetailFamily::WitnessStageEvidence)?,
        "ripr check --base trunk --json"
    );

    // A base with shell metacharacters stays one quoted argument.
    let hostile = "feat;rm -rf x";
    let (quoted, _) = routes(Some(hostile))?;
    assert_eq!(
        route_of(&quoted, RepairCardDetailFamily::WitnessStageEvidence)?,
        format!("ripr check --base {} --json", shell_arg(hostile))
    );
    assert_ne!(shell_arg(hostile), hostile);

    let (default, default_id) = routes(None)?;
    assert_eq!(
        route_of(&default, RepairCardDetailFamily::FixInstruction)?,
        format!("ripr explain {finding_id}")
    );
    assert_eq!(
        route_of(&default, RepairCardDetailFamily::WitnessStageEvidence)?,
        "ripr check --json"
    );
    // Routes are presentation: the base never changes card identity.
    assert_eq!(named_id, default_id);
    Ok(())
}

#[test]
fn oversized_card_expression_needs_the_exact_current_packet() -> Result<(), String> {
    let budget = RepairCardBudget::default();
    // Escapes exceed the JSON wire budget even though the source fits.
    let expression = "\\".repeat(budget.max_inline_detail_bytes / 2);
    let mut source = RepairCardDetailSource::current(
        RepairCardDetailFamily::CanonicalPacket,
        "ripr agent packet --seam-id selected --json",
        serde_json::json!({"packets": [
            {"seam_id": "sibling", "changed_expression": expression},
            {"seam_id": "selected", "changed_expression": "other"}
        ]}),
    );
    let summary = |source: &RepairCardDetailSource| {
        card_expression_summary(
            &expression,
            "selected",
            std::slice::from_ref(source),
            &budget,
        )
    };
    assert_eq!(summary(&source)?, expression);
    source.content["packets"][1]["changed_expression"] = serde_json::json!(expression);
    assert!(summary(&source)?.contains("canonical packet"));
    source.state = RepairCardDetailState::Stale;
    assert_eq!(summary(&source)?, expression);
    Ok(())
}

#[test]
fn packet_queue_omission_marks_canonical_packet_unavailable() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let empty_packet = r#"{"schema_version":"0.5","packets":[]}"#;
    let card = assemble_repair_card(&facts_for(&entry, empty_packet))?;
    let reference = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::CanonicalPacket)
        .ok_or_else(|| "canonical packet reference missing".to_string())?;
    if reference.state != RepairCardDetailState::Unavailable {
        return Err(
            "a seam the packet queue omits must not project a current canonical packet".to_string(),
        );
    }
    if reference
        .unavailable_reason
        .as_deref()
        .is_none_or(str::is_empty)
    {
        return Err("the omitted packet must record an exact unavailable reason".to_string());
    }
    Ok(())
}

fn attempt_at(repository_head: &str, seam_id: &str) -> Result<RepairAttemptManifest, String> {
    Ok(RepairAttemptManifest {
        schema_version: REPAIR_ATTEMPT_SCHEMA_VERSION.to_string(),
        kind: "repair_attempt".to_string(),
        repair_attempt_id: RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")
            .map_err(|error| format!("test attempt id: {error}"))?,
        state: RepairAttemptState::AwaitingEdit,
        root: ".".to_string(),
        repository_head: repository_head.to_string(),
        producer_version: "test".to_string(),
        seam_id: seam_id.to_string(),
        gap_binding: None,
        created_unix_ms: 0,
        artifacts: Vec::new(),
        next_command: "ripr agent repair --root . --seam-id seam-a --phase after".to_string(),
        limitations: Vec::new(),
        non_claims: Vec::new(),
        after: None,
        focused_receipt_evaluation: None,
        last_after_refusal: None,
        after_refusal_count: 0,
        after_refusal_history: Vec::new(),
        terminal_artifacts: Vec::new(),
        store: None,
    })
}

#[test]
fn attempt_recorded_at_another_head_is_stale_not_current() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let attempt = attempt_at("deadbeef", entry.seam.id().as_str())?;
    let packet = packet_for(&entry);
    let mut facts = facts_for(&entry, &packet);
    facts.attempt = Some(&attempt);
    let card = assemble_repair_card(&facts)?;
    let reference = card
        .detail_references
        .iter()
        .find(|reference| reference.family == RepairCardDetailFamily::RepairAttemptStatus)
        .ok_or_else(|| "repair attempt reference missing".to_string())?;
    if reference.state != RepairCardDetailState::Stale {
        return Err(
            "an attempt recorded at another head must project stale, not current".to_string(),
        );
    }
    if reference.route.as_deref().is_none() {
        return Err("a stale attempt keeps its typed status route".to_string());
    }
    Ok(())
}

#[test]
fn dirty_evidence_tree_projects_accepted_dirty_draft_on_both_axes() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let packet = packet_for(&entry);
    let mut facts = facts_for(&entry, &packet);
    facts.currentness = RepairCardSnapshotCurrentness::AcceptedDirtyDraft;
    let card = assemble_repair_card(&facts)?;
    if card.snapshot.currentness != RepairCardSnapshotCurrentness::AcceptedDirtyDraft {
        return Err(
            "a dirty evidence scope must project accepted_dirty_draft on the snapshot axis"
                .to_string(),
        );
    }
    if card.done_when.currentness != CardCurrentnessGoal::AcceptedDirtyDraft {
        return Err(
            "a dirty evidence scope must project accepted_dirty_draft on the done_when axis"
                .to_string(),
        );
    }
    // The dirty-draft state is load-bearing identity, not presentation.
    let clean = assemble_repair_card(&facts_for(&entry, &packet))?;
    if clean.repair_card_id == card.repair_card_id {
        return Err("the currentness projection must remint the semantic identity".to_string());
    }
    Ok(())
}

#[test]
fn clean_evidence_tree_projects_current_on_both_axes() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let packet = packet_for(&entry);
    let card = assemble_repair_card(&facts_for(&entry, &packet))?;
    if card.snapshot.currentness != RepairCardSnapshotCurrentness::Current {
        return Err("a clean evidence scope must project current on the snapshot axis".to_string());
    }
    if card.done_when.currentness != CardCurrentnessGoal::Current {
        return Err(
            "a clean evidence scope must project current on the done_when axis".to_string(),
        );
    }
    Ok(())
}

/// #5005: the packet bytes the card content-hashes must carry no absolute
/// checkout spelling. Binding the checkout the way the pre-fix producer
/// did (`bound_root`) would embed the absolutized working directory in
/// every `next`-block command string and leak it into
/// `detail_digest`.
#[test]
fn card_packet_json_binds_no_checkout_spelling() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let first = card_packet_json(&entry);
    let second = card_packet_json(&entry);
    if first != second {
        return Err("the content-bound packet render is not deterministic".to_string());
    }
    let bound_cwd = crate::agent::loop_commands::bound_root(".");
    if bound_cwd == "." {
        return Err("the test working directory must resolve to an absolute root".to_string());
    }
    if first.contains(&bound_cwd) {
        return Err(
            "the content-bound packet render leaks the absolute checkout spelling".to_string(),
        );
    }
    Ok(())
}

/// #23864: `card_packet_json` feeds `detail_digest` / card identity, so its
/// `suggested_test_command` must stay rootless and never read Cargo manifests
/// from the process launch directory (RIPR-SPEC-0192 authority 4).
#[test]
fn card_packet_json_suggested_command_does_not_read_launch_directory() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::{
        RelatedTestGrip, RelationConfidence, RelationReason, TestTargetEvidence,
    };
    use crate::domain::{
        MissingDiscriminatorFact, OracleKind, OracleStrength, ValueContext, ValueFact,
    };

    let seam = boundary_seam();
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: vec![std::sync::Arc::new(RelatedTestGrip {
            assertion_targets_non_function: None,
            test_name: "below_threshold_has_no_discount".to_string(),
            file: std::path::PathBuf::from("tests/pricing.rs"),
            line: 12,
            test_target: Some(TestTargetEvidence::fixture(
                "below_threshold_has_no_discount",
                std::path::Path::new("tests/pricing.rs"),
                12,
            )),
            oracle_kind: OracleKind::ExactValue,
            oracle_strength: OracleStrength::Strong,
            evidence_summary: "exact value assertion".to_string(),
            relation_reason: RelationReason::DirectOwnerCall,
            relation_confidence: RelationConfidence::High,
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
    let entry = ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::WeaklyGripped,
    };
    let json = card_packet_json(&entry);
    let value: serde_json::Value =
        serde_json::from_str(&json).map_err(|err| format!("card packet JSON parse: {err}"))?;
    let command = value["packets"][0]["suggested_test_command"]
        .as_str()
        .ok_or_else(|| format!("card packet has no suggested_test_command: {json}"))?;
    let name = value["packets"][0]["recommended_test"]["name"]
        .as_str()
        .ok_or_else(|| format!("card packet has no recommended test name: {json}"))?;
    assert_eq!(
        command,
        format!(
            "cargo test {}",
            crate::agent::loop_commands::shell_arg(name)
        ),
        "card canonical packet must not bind launch-directory manifests: {command}"
    );
    Ok(())
}

/// #5005: equivalent evidence assembled through the producer's own
/// content-bound render mints one card identity — the packet content
/// carries no root spelling to differ on.
#[test]
fn equivalent_evidence_mints_one_card_identity_through_the_portable_render() -> Result<(), String> {
    let entry = weakly_gripped_entry();
    let first = card_packet_json(&entry);
    let second = card_packet_json(&entry);
    let first_card = assemble_repair_card(&facts_for(&entry, &first))?;
    let second_card = assemble_repair_card(&facts_for(&entry, &second))?;
    if first_card.repair_card_id != second_card.repair_card_id {
        return Err("equivalent evidence minted different card identities".to_string());
    }
    if first_card.complete_evidence_digest != second_card.complete_evidence_digest {
        return Err(
            "equivalent evidence minted different complete evidence identities".to_string(),
        );
    }
    Ok(())
}

/// #5008 review: the probe pathspecs keep the filesystem spelling.
/// `display_path` percent-encodes `%` for presentation; feeding that
/// spelling to git would probe a path that does not exist and silently
/// read a dirty scope as clean.
#[test]
fn evidence_probe_paths_keep_the_filesystem_spelling() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/price%off.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let seam_id = seam.id().clone();
    let entry = ClassifiedSeam {
        seam,
        evidence: TestGripEvidence {
            seam_id,
            related_tests: Vec::new(),
            reach: stage(StageState::Yes),
            unresolved_reach_limit: None,
            activate: stage(StageState::Yes),
            propagate: stage(StageState::Yes),
            observe: stage(StageState::Yes),
            discriminate: stage(StageState::No),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
            repair_target_spelled_function_names: BTreeMap::new(),
        },
        class: SeamGripClass::WeaklyGripped,
    };
    let paths = evidence_probe_paths(&entry);
    if paths != vec![std::path::PathBuf::from("src/price%off.rs")] {
        return Err(format!(
            "the probe must use the filesystem spelling, got {paths:?}"
        ));
    }
    Ok(())
}

/// #5008: a probe failure fails closed — no card, hence no `current`
/// claim. A `.git` file with a dangling `gitdir:` pointer is fatal in
/// every git version (unlike an invalid `.git` directory, which some
/// versions skip during discovery), so the probe errors exactly as it
/// would outside a repo, independent of where the test temp directory
/// lives.
#[test]
fn evidence_tree_currentness_probe_failure_fails_closed() -> Result<(), String> {
    let probe_root = std::env::temp_dir().join(format!(
        "ripr-card-currentness-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock error: {error}"))?
            .as_nanos()
    ));
    std::fs::create_dir_all(&probe_root)
        .map_err(|error| format!("probe fixture directory failed: {error}"))?;
    std::fs::write(probe_root.join(".git"), "gitdir: /nonexistent/ripr-probe\n")
        .map_err(|error| format!("probe fixture gitfile failed: {error}"))?;
    let entry = weakly_gripped_entry();
    let outcome = evidence_tree_currentness(&probe_root, &entry);
    std::fs::remove_dir_all(&probe_root)
        .map_err(|error| format!("probe fixture cleanup failed: {error}"))?;
    let Err(_message) = outcome else {
        return Err(
            "a dirty-state probe failure must fail closed, not default to current".to_string(),
        );
    };
    Ok(())
}

/// Run one fixture git command with the repository-routing environment
/// removed: a hook or caller carrying GIT_DIR/GIT_WORK_TREE would
/// redirect the fixture setup at that repository instead of the temp
/// fixture.
fn currentness_test_git(root: &std::path::Path, args: &[&str]) -> Result<(), String> {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .args(args)
        .output()
        .map_err(|error| format!("git {args:?} failed to run: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn currentness_git_fixture(label: &str) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-card-currentness-batch-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock error: {error}"))?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("fixture src failed: {error}"))?;
    currentness_test_git(&root, &["init", "--initial-branch", "main"])
        .or_else(|_| currentness_test_git(&root, &["init"]))?;
    currentness_test_git(&root, &["config", "user.email", "test@example.com"])?;
    currentness_test_git(&root, &["config", "user.name", "Test"])?;
    currentness_test_git(&root, &["config", "commit.gpgsign", "false"])?;
    Ok(root)
}

fn entry_for_file(file: &str) -> ClassifiedSeam {
    weakly_gripped_entry_for_seam(RepoSeam::new(
        file,
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        8,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    ))
}

/// #7292 discriminating test: the batched currentness probe serves many
/// bound seams with ONE `git status` child. Before the batch, the MCP
/// refresh ran one child per bound seam (twenty sequential children for
/// one mid-corpus refresh). With the probe back on a per-entry loop
/// (pre-fix shape), the child count rises with the seam count and this
/// assertion fails.
#[test]
fn batched_currentness_spawns_one_child_for_many_seams() -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let root = currentness_git_fixture("one-child")?;
    let result = (|| -> Result<(), String> {
        let mut entries = Vec::new();
        for index in 0..25 {
            let file = format!("src/seam_{index:02}.rs");
            std::fs::write(root.join(&file), format!("pub fn f_{index}() {{}}\n"))
                .map_err(|error| format!("write {file}: {error}"))?;
            entries.push(entry_for_file(&file));
        }
        currentness_test_git(&root, &["add", "."])?;
        currentness_test_git(&root, &["commit", "-q", "-m", "base"])?;
        // One tracked edit: seam 00's scope is dirty, the rest clean.
        std::fs::write(root.join("src/seam_00.rs"), "pub fn dirty() {}\n")
            .map_err(|error| format!("dirty write: {error}"))?;

        let refs: Vec<&ClassifiedSeam> = entries.iter().collect();
        // Differential child count: other lib tests probe concurrently
        // and share this process-global counter, so the assertion reads
        // the counter across a one-seam run and the 25-seam run. The
        // batched probe is flat in the seam count (delta ~0, tolerating
        // a racing probe); the pre-fix per-entry loop grows with the
        // seam count (delta 24).
        CURRENTNESS_PROBE_CHILDREN.store(0, Ordering::Release);
        let _single_outcomes = evidence_tree_currentness_batch(&root, &refs[..1])?;
        let after_single = CURRENTNESS_PROBE_CHILDREN.load(Ordering::Acquire);
        let outcomes = evidence_tree_currentness_batch(&root, &refs)?;
        let after_all = CURRENTNESS_PROBE_CHILDREN.load(Ordering::Acquire);
        let delta = after_all.saturating_sub(after_single);
        // The bound sits far from both shapes: the batched probe is flat
        // (delta ~0 plus concurrent-probe noise), the per-entry loop
        // grows by 24. Concurrent lib tests share this process-global
        // counter, so the tolerance absorbs a racing probe burst while
        // staying well under the per-entry delta.
        if delta > 12 {
            return Err(format!(
                "the currentness probe grew from {after_single} to {after_all} git children \
                     between 1 and 25 seams: it is per-entry, not batched"
            ));
        }
        if outcomes[0] != RepairCardSnapshotCurrentness::AcceptedDirtyDraft {
            return Err("the dirty seam must read AcceptedDirtyDraft".to_string());
        }
        if outcomes[1..]
            .iter()
            .any(|outcome| *outcome != RepairCardSnapshotCurrentness::Current)
        {
            return Err("the clean seams must read Current".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The batch keeps the single-entry contract per seam: over a fixture
/// mixing a tracked edit, an untracked draft and an ignored file, every
/// batched outcome equals the per-entry probe's own.
#[test]
fn batched_currentness_matches_the_single_probe_per_entry() -> Result<(), String> {
    let root = currentness_git_fixture("parity")?;
    let result = (|| -> Result<(), String> {
        std::fs::write(root.join("src/tracked.rs"), "pub fn a() {}\n")
            .map_err(|error| format!("write: {error}"))?;
        std::fs::write(root.join("src/ignored.rs"), "pub fn b() {}\n")
            .map_err(|error| format!("write: {error}"))?;
        currentness_test_git(&root, &["add", "src/tracked.rs"])?;
        currentness_test_git(&root, &["commit", "-q", "-m", "base"])?;
        std::fs::write(root.join(".gitignore"), "src/ignored.rs\n")
            .map_err(|error| format!("gitignore: {error}"))?;
        std::fs::write(root.join("src/untracked.rs"), "pub fn c() {}\n")
            .map_err(|error| format!("write: {error}"))?;
        // Fixture roles: `src/ignored.rs` stays untracked and ignored
        // (the probe uses --ignored, so its scope reads dirty), and
        // `src/untracked.rs` stays untracked and reported.
        let entries = [
            entry_for_file("src/tracked.rs"),
            entry_for_file("src/untracked.rs"),
            entry_for_file("src/ignored.rs"),
            entry_for_file("src/missing.rs"),
        ];
        // The tracked file gets a working-tree edit (dirty scope).
        std::fs::write(root.join("src/tracked.rs"), "pub fn a2() {}\n")
            .map_err(|error| format!("edit: {error}"))?;

        let refs: Vec<&ClassifiedSeam> = entries.iter().collect();
        let batched = evidence_tree_currentness_batch(&root, &refs)?;
        for (entry, batched) in entries.iter().zip(&batched) {
            let single = evidence_tree_currentness(&root, entry)?;
            if *batched != single {
                return Err(format!(
                    "batched outcome {batched:?} diverges from the single probe {single:?} for \
                         {}",
                    entry.seam.file().display()
                ));
            }
        }
        // Sanity on the fixture itself: the edited tracked file reads
        // dirty, the absent file reads current.
        if batched[0] != RepairCardSnapshotCurrentness::AcceptedDirtyDraft {
            return Err("the edited tracked file must be dirty".to_string());
        }
        if batched[3] != RepairCardSnapshotCurrentness::Current {
            return Err("the absent file must be current".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #5007: the producer split keeps the typed kind and the verbatim human
/// prose together on every path, and the `String` conversion (what LSP
/// omission and the usability measurement consume) preserves the prose.
#[test]
fn agent_card_error_split_carries_kind_and_prose() -> Result<(), String> {
    let refusal = AgentCardError::witness_unavailable("witness prose".to_string());
    match &refusal {
        AgentCardError::Refusal { kind, message } => {
            if *kind != AgentCardRefusalKind::WitnessUnavailable {
                return Err("the witness failure must carry the witness kind".to_string());
            }
            if message != "witness prose" {
                return Err("the refusal must keep the verbatim human prose".to_string());
            }
        }
        AgentCardError::Operational(_) => {
            return Err("the witness failure is a refusal, not operational".to_string());
        }
    }
    if refusal.message() != "witness prose" {
        return Err("message() must render the verbatim human prose".to_string());
    }
    let rendered: String = refusal.into();
    if rendered != "witness prose" {
        return Err("the String rendering must stay the human prose".to_string());
    }
    match AgentCardError::identity_unnameable("identity prose".to_string()) {
        AgentCardError::Refusal {
            kind: AgentCardRefusalKind::IdentityUnnameable,
            ..
        } => {}
        _ => return Err("identity failure must carry the identity kind".to_string()),
    }
    match AgentCardError::budget_overflow("budget prose".to_string()) {
        AgentCardError::Refusal {
            kind: AgentCardRefusalKind::BudgetOverflow,
            ..
        } => {}
        _ => return Err("builder failure must carry the budget kind".to_string()),
    }
    match AgentCardError::operational("ops prose".to_string()) {
        AgentCardError::Operational(message) if message == "ops prose" => {}
        _ => return Err("operational failures must stay operational".to_string()),
    }
    Ok(())
}

#[test]
fn seams_a_finding_join_reads_keeps_every_seam_the_route_can_read() -> Result<(), String> {
    // #18343: the repair route classifies only the seams this selection
    // keeps. Every join that reads a seam for the selected finding must give
    // the same answer on the kept seams as on the whole file, and an excluded
    // seam must never bind to the selected finding. Mixed `file::owner`
    // spellings make a competing finding name a seam the selected one does
    // not.
    let seam = |owner: &str, offset: usize, line: usize| {
        RepoSeam::new(
            "src/pricing.rs",
            owner,
            SeamKind::PredicateBoundary,
            offset,
            line,
            "amount >= discount_threshold",
            RequiredDiscriminator::BoundaryValue {
                description: "amount >= discount_threshold".to_string(),
            },
            ExpectedSink::ReturnValue,
        )
    };
    let seams = vec![
        seam("pricing::discounted_total", 10, 2),
        seam("src/pricing.rs::pricing::discounted_total", 20, 5),
        seam(
            "src/pricing.rs::src/pricing.rs::pricing::discounted_total",
            30,
            5,
        ),
        seam("pricing::other", 40, 2),
    ];
    let selected = producer_gap_finding(
        "probe:selected",
        "gap:selected",
        "src/pricing.rs",
        "pricing::discounted_total",
        "predicate",
    );
    let competing = producer_gap_finding(
        "probe:competing",
        "gap:competing",
        "src/pricing.rs",
        "src/pricing.rs::pricing::discounted_total",
        "predicate",
    );
    let unrelated = producer_gap_finding(
        "probe:unrelated",
        "gap:unrelated",
        "src/pricing.rs",
        "pricing::other",
        "predicate",
    );
    let findings = vec![selected.clone(), competing, unrelated];
    let gap = selected
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "the selected finding must carry a canonical gap".to_string())?;

    let kept = seams_a_finding_join_reads(gap, &findings, &seams);
    if kept != vec![true, true, true, false] {
        return Err(format!(
            "expected the competing finding's seam kept, got {kept:?}"
        ));
    }
    let alone = seams_a_finding_join_reads(gap, std::slice::from_ref(&selected), &seams);
    if alone != vec![true, true, false, false] {
        return Err(format!(
            "without competitors only named seams stay, got {alone:?}"
        ));
    }

    let whole: Vec<ClassifiedSeam> = seams
        .iter()
        .cloned()
        .map(weakly_gripped_entry_for_seam)
        .collect();
    let filtered: Vec<ClassifiedSeam> = whole
        .iter()
        .zip(&kept)
        .filter(|(_, keep)| **keep)
        .map(|(entry, _)| entry.clone())
        .collect();
    // The route passes each entry's canonical gap id; any `Some` id reaches
    // the producer branch, which is the join this selection mirrors.
    let gap_id = |entry: &ClassifiedSeam| {
        crate::analysis::canonical_gap::canonical_gap_identity(entry)
            .map(|identity| identity.id)
            .unwrap_or_else(|| "gap:none".to_string())
    };
    let mut selected_bound = 0;
    for (entry, keep) in whole.iter().zip(&kept) {
        let id = gap_id(entry);
        let on_whole =
            finding_for_seam(&findings, entry, Some(id.as_str()), &whole).map(|f| f.id.clone());
        if on_whole.as_deref() == Some("probe:selected") {
            selected_bound += 1;
        }
        let by_location = finding_names_seam_by_location(&selected, entry, &whole);
        if *keep {
            let on_kept = finding_for_seam(&findings, entry, Some(id.as_str()), &filtered)
                .map(|f| f.id.clone());
            if on_whole != on_kept {
                return Err(format!(
                    "{}: binding differs, whole {on_whole:?} kept {on_kept:?}",
                    entry.seam.owner()
                ));
            }
            if by_location != finding_names_seam_by_location(&selected, entry, &filtered) {
                return Err(format!("{}: location join differs", entry.seam.owner()));
            }
        } else if on_whole.as_deref() == Some("probe:selected") || by_location {
            return Err(format!(
                "excluded seam {} names the selected finding",
                entry.seam.owner()
            ));
        }
    }
    if selected_bound != 1 {
        return Err(format!(
            "the fixture must bind exactly one seam to the selected finding, got {selected_bound}"
        ));
    }
    let tied_owners = |candidates: &[ClassifiedSeam]| -> Vec<String> {
        seams_tied_on_finding_line(&selected, candidates)
            .into_iter()
            .map(|entry| entry.seam.owner().to_string())
            .collect()
    };
    if tied_owners(&whole) != tied_owners(&filtered) {
        return Err("the tied-seam join differs on the kept seams".to_string());
    }
    Ok(())
}
