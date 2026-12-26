#![cfg(not(ripr_lib_test_skip = "analysis::seam_classification"))]
use super::*;
use crate::analysis::seams::{ExpectedSink, RepoSeam, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::TestGripEvidence;
use crate::domain::{
    Confidence, DiscriminatorShape, MissingDiscriminatorFact, StageEvidence, StageState,
};
use std::collections::BTreeMap;

fn sample_seam() -> RepoSeam {
    RepoSeam::new(
        "src/pricing.rs",
        "pricing::discounted_total",
        SeamKind::PredicateBoundary,
        42,
        7,
        "amount >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
}

fn stage(state: StageState) -> StageEvidence {
    StageEvidence::new(state, Confidence::Medium, "test stage")
}

fn evidence_with(
    reach: StageState,
    activate: StageState,
    propagate: StageState,
    observe: StageState,
    discriminate: StageState,
    missing: Vec<MissingDiscriminatorFact>,
) -> TestGripEvidence {
    TestGripEvidence {
        seam_id: sample_seam().id().clone(),
        related_tests: Vec::new(),
        reach: stage(reach),
        unresolved_reach_limit: None,
        activate: stage(activate),
        propagate: stage(propagate),
        observe: stage(observe),
        discriminate: stage(discriminate),
        observed_values: Vec::new(),
        missing_discriminators: missing,
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: std::collections::BTreeMap::new(),
    }
}

fn no_missing() -> Vec<MissingDiscriminatorFact> {
    Vec::new()
}

fn one_missing() -> Vec<MissingDiscriminatorFact> {
    vec![MissingDiscriminatorFact {
        value: "threshold (equality boundary)".to_string(),
        reason: "observed values do not include the equality-boundary case".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Other,
        drafted_boundary: None,
    }]
}

#[test]
fn given_all_ripr_stages_yes_and_strong_oracle_then_seam_is_strongly_gripped() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::StronglyGripped
    );
}

#[test]
fn weak_reach_never_reads_strongly_gripped_even_with_every_other_stage_yes() {
    // #5335: proximity-only related tests leave reach `weak` (the owner
    // may run unseen); their oracles cannot make the seam strongly gripped.
    let evidence = evidence_with(
        StageState::Weak,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::Opaque
    );
}

#[test]
fn given_related_tests_with_missing_boundary_discriminator_then_seam_is_weakly_gripped() {
    // Reach + activate + observe are all Yes; the only gap is a
    // missing equality-boundary discriminator hypothesis.
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        one_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::WeaklyGripped
    );
}

#[test]
fn filesystem_withdrawal_never_raises_a_seam_class() {
    // #4292: a stale terminal recapture withdraws target-bearing facts,
    // including `missing_discriminators`. Clearing that list alone would lift
    // an all-`Yes` weak grip to `StronglyGripped`; withdrawal demotes the
    // stages instead, so every input classifies `Opaque` (never stronger).
    use crate::analysis::test_grip_evidence::{EvidencePass, FILESYSTEM_CURRENTNESS_WITHDRAWN};
    let weak = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        one_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &weak),
        SeamGripClass::WeaklyGripped
    );
    let strong = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    let ungripped = evidence_with(
        StageState::No,
        StageState::No,
        StageState::No,
        StageState::No,
        StageState::No,
        no_missing(),
    );
    let mut withdrawn = vec![weak, strong, ungripped];
    EvidencePass::withdraw_target_bearing_evidence(&mut withdrawn);
    // A second withdrawal (first stage, then the joined rest) is idempotent.
    EvidencePass::withdraw_target_bearing_evidence(&mut withdrawn);
    for evidence in &withdrawn {
        assert!(evidence.missing_discriminators.is_empty());
        assert!(evidence.new_test_target.is_none());
        assert_eq!(evidence.reach.state, StageState::Opaque);
        assert_eq!(evidence.reach.summary, FILESYSTEM_CURRENTNESS_WITHDRAWN);
        for stage in [
            &evidence.activate,
            &evidence.propagate,
            &evidence.observe,
            &evidence.discriminate,
        ] {
            assert_eq!(stage.state, StageState::Unknown);
        }
        assert_eq!(
            classify_seam(&sample_seam(), evidence),
            SeamGripClass::Opaque
        );
    }
}

#[test]
fn given_activation_unknown_then_weak_evidence_is_activation_unknown_not_weak_grip() {
    // The mutation spot check found pilot's top `weakly_gripped` seams of
    // these shapes mostly caught by real mutants: a boundary hint with no
    // observed activation value, and a weak oracle from tests ripr only
    // relates by file. Neither establishes that a test runs the seam.
    for (discriminate, missing) in [
        (StageState::Yes, one_missing()),
        (StageState::Weak, no_missing()),
    ] {
        let unknown_activation = evidence_with(
            StageState::Yes,
            StageState::Unknown,
            StageState::Yes,
            StageState::Yes,
            discriminate.clone(),
            missing.clone(),
        );
        assert_eq!(
            classify_seam(&sample_seam(), &unknown_activation),
            SeamGripClass::ActivationUnknown
        );
        // Established activation keeps the same evidence a weak grip.
        let activated = evidence_with(
            StageState::Yes,
            StageState::Yes,
            StageState::Yes,
            StageState::Yes,
            discriminate,
            missing,
        );
        assert_eq!(
            classify_seam(&sample_seam(), &activated),
            SeamGripClass::WeaklyGripped
        );
    }
}

#[test]
fn given_no_related_tests_then_seam_is_ungripped() {
    let evidence = evidence_with(
        StageState::No,
        StageState::No,
        StageState::No,
        StageState::No,
        StageState::No,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::Ungripped
    );
}

#[test]
fn given_reach_yes_but_discriminate_no_then_seam_is_reachable_unrevealed() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::No,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::ReachableUnrevealed
    );
}

#[test]
fn given_activation_unknown_then_seam_class_is_activation_unknown() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Unknown,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::ActivationUnknown
    );
}

#[test]
fn given_propagate_unknown_then_seam_class_is_propagation_unknown() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Unknown,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::PropagationUnknown
    );
}

#[test]
fn given_observe_unknown_then_seam_class_is_observation_unknown() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Unknown,
        StageState::Yes,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::ObservationUnknown
    );
}

#[test]
fn given_discriminate_unknown_then_seam_class_is_discrimination_unknown() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Unknown,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::DiscriminationUnknown
    );
}

#[test]
fn given_opaque_static_limitation_then_seam_class_is_opaque() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Opaque,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::Opaque
    );
}

#[test]
fn weak_discriminate_maps_to_weakly_gripped_even_without_missing_discriminators() {
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Weak,
        no_missing(),
    );
    assert_eq!(
        classify_seam(&sample_seam(), &evidence),
        SeamGripClass::WeaklyGripped
    );
}

#[test]
fn headline_eligibility_matches_spec_table() {
    let headline = [
        SeamGripClass::Ungripped,
        SeamGripClass::WeaklyGripped,
        SeamGripClass::ReachableUnrevealed,
        SeamGripClass::ActivationUnknown,
        SeamGripClass::PropagationUnknown,
        SeamGripClass::ObservationUnknown,
        SeamGripClass::DiscriminationUnknown,
    ];
    for class in headline {
        assert!(
            class.is_headline_eligible(),
            "{} should be headline-eligible",
            class.as_str()
        );
    }
    let visible_only = [
        SeamGripClass::StronglyGripped,
        SeamGripClass::Opaque,
        SeamGripClass::Intentional,
        SeamGripClass::Suppressed,
    ];
    for class in visible_only {
        assert!(
            !class.is_headline_eligible(),
            "{} should not be headline-eligible",
            class.as_str()
        );
    }
}

#[test]
fn intentional_and_suppressed_render_their_strings() {
    // Variant placeholder: classification PR does not emit these
    // automatically; declared-intent / suppression PRs do. Pin the
    // string table so that future logic stays consistent.
    assert_eq!(SeamGripClass::Intentional.as_str(), "intentional");
    assert_eq!(SeamGripClass::Suppressed.as_str(), "suppressed");
}

#[test]
fn classify_seams_returns_one_classified_seam_per_input() {
    let seam = sample_seam();
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );
    let classified = classify_seams(std::slice::from_ref(&seam), std::slice::from_ref(&evidence));
    assert_eq!(classified.len(), 1);
    assert_eq!(classified[0].class, SeamGripClass::StronglyGripped);
    assert_eq!(classified[0].seam.id(), seam.id());
}

#[test]
fn classify_seams_pairs_evidence_by_seam_id_not_index() -> Result<(), String> {
    // Regression for chatgpt-codex review on PR #237: evidence is
    // sorted by seam_id while seams are sorted by (file, byte_offset,
    // kind, owner). Index-alignment misattributes evidence; pairing
    // must be by seam_id.
    let strong_seam = RepoSeam::new(
        "src/a.rs",
        "a::strong",
        SeamKind::PredicateBoundary,
        10,
        1,
        "x >= 1",
        RequiredDiscriminator::BoundaryValue {
            description: "x >= 1".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let ungripped_seam = RepoSeam::new(
        "src/b.rs",
        "b::ungripped",
        SeamKind::ReturnValue,
        20,
        2,
        "answer",
        RequiredDiscriminator::ReturnValue {
            description: "answer".to_string(),
        },
        ExpectedSink::ReturnValue,
    );

    let strong_evidence = TestGripEvidence {
        seam_id: strong_seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Yes),
        observed_values: Vec::new(),
        missing_discriminators: no_missing(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    let ungripped_evidence = TestGripEvidence {
        seam_id: ungripped_seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::No),
        unresolved_reach_limit: None,
        activate: stage(StageState::No),
        propagate: stage(StageState::No),
        observe: stage(StageState::No),
        discriminate: stage(StageState::No),
        observed_values: Vec::new(),
        missing_discriminators: no_missing(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };

    // Seams in one order, evidence in the OPPOSITE order. With
    // index-alignment this would swap their classifications.
    let seams = [strong_seam.clone(), ungripped_seam.clone()];
    let evidence = [ungripped_evidence, strong_evidence];

    let classified = classify_seams(&seams, &evidence);
    assert_eq!(classified.len(), 2);

    let strong_record = classified
        .iter()
        .find(|c| c.seam.id() == strong_seam.id())
        .ok_or_else(|| "strong seam not classified".to_string())?;
    let ungripped_record = classified
        .iter()
        .find(|c| c.seam.id() == ungripped_seam.id())
        .ok_or_else(|| "ungripped seam not classified".to_string())?;

    assert_eq!(strong_record.class, SeamGripClass::StronglyGripped);
    assert_eq!(ungripped_record.class, SeamGripClass::Ungripped);
    Ok(())
}
#[test]
fn classify_seams_skips_seams_without_matching_evidence() {
    let seam = sample_seam();
    let unrelated_seam = RepoSeam::new(
        "src/other.rs",
        "other::path",
        SeamKind::ReturnValue,
        99,
        1,
        "value",
        RequiredDiscriminator::ReturnValue {
            description: "value".to_string(),
        },
        ExpectedSink::ReturnValue,
    );

    let evidence = TestGripEvidence {
        seam_id: unrelated_seam.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::Yes),
        unresolved_reach_limit: None,
        activate: stage(StageState::Yes),
        propagate: stage(StageState::Yes),
        observe: stage(StageState::Yes),
        discriminate: stage(StageState::Yes),
        observed_values: Vec::new(),
        missing_discriminators: no_missing(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };

    let classified = classify_seams(std::slice::from_ref(&seam), &[evidence]);
    assert!(classified.is_empty());
}

#[test]
fn classify_seams_uses_matching_evidence_when_orphan_evidence_is_present() {
    let seam = sample_seam();
    let orphan = RepoSeam::new(
        "src/orphan.rs",
        "orphan::path",
        SeamKind::ReturnValue,
        111,
        3,
        "orphan",
        RequiredDiscriminator::ReturnValue {
            description: "orphan".to_string(),
        },
        ExpectedSink::ReturnValue,
    );

    let orphan_evidence = TestGripEvidence {
        seam_id: orphan.id().clone(),
        related_tests: Vec::new(),
        reach: stage(StageState::No),
        unresolved_reach_limit: None,
        activate: stage(StageState::No),
        propagate: stage(StageState::No),
        observe: stage(StageState::No),
        discriminate: stage(StageState::No),
        observed_values: Vec::new(),
        missing_discriminators: no_missing(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    let matching_evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Weak,
        no_missing(),
    );

    let classified = classify_seams(
        std::slice::from_ref(&seam),
        &[orphan_evidence, matching_evidence],
    );
    assert_eq!(classified.len(), 1);
    assert_eq!(classified[0].seam.id(), seam.id());
    assert_eq!(classified[0].class, SeamGripClass::WeaklyGripped);
}

#[test]
fn classify_seams_owned_matches_borrowed_classification() {
    let seam = sample_seam();
    let evidence = evidence_with(
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        StageState::Yes,
        no_missing(),
    );

    let borrowed = classify_seams(std::slice::from_ref(&seam), std::slice::from_ref(&evidence));
    let owned = classify_seams_owned(vec![seam], vec![evidence]);

    assert_eq!(borrowed.len(), 1);
    assert_eq!(owned.len(), 1);
    assert_eq!(owned[0].seam.id(), borrowed[0].seam.id());
    assert_eq!(owned[0].evidence.seam_id, borrowed[0].evidence.seam_id);
    assert_eq!(owned[0].class, borrowed[0].class);
}
