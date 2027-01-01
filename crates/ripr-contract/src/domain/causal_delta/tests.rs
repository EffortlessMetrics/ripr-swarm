use super::*;

fn state(
    gap_state: impl Into<GapState>,
    oracle_strength: OracleStrength,
) -> CanonicalEvidenceState {
    CanonicalEvidenceState::new(
        "crate::pricing::discount",
        "predicate:amount>=threshold",
        "amount==threshold",
        gap_state,
        oracle_strength,
    )
}

#[test]
fn closed_attribution_vocabulary_serializes_stably() {
    let labels = [
        DeltaAttribution::IntroducedByChange,
        DeltaAttribution::WeakenedByChange,
        DeltaAttribution::ReintroducedByChange,
        DeltaAttribution::ResolvedByChange,
        DeltaAttribution::ChangedSurfaceExisting,
        DeltaAttribution::AdjacentPreexisting,
        DeltaAttribution::BaselineExisting,
        DeltaAttribution::ComparisonUnknown,
    ];
    assert_eq!(
        labels.map(DeltaAttribution::as_str),
        [
            "introduced_by_change",
            "weakened_by_change",
            "reintroduced_by_change",
            "resolved_by_change",
            "changed_surface_existing",
            "adjacent_preexisting",
            "baseline_existing",
            "comparison_unknown",
        ]
    );
}

#[test]
fn supporting_vocabularies_and_coverage_are_typed() {
    let bases = [
        AttributionBasis::SameCanonicalOwner,
        AttributionBasis::SameBehaviorIdentity,
        AttributionBasis::SameDiscriminator,
        AttributionBasis::OracleStrengthDecreased,
        AttributionBasis::OracleStrengthIncreased,
        AttributionBasis::GapStateChanged,
        AttributionBasis::UnchangedEvidence,
        AttributionBasis::BaseItemAbsent,
        AttributionBasis::HeadItemAbsent,
        AttributionBasis::BaseSnapshotUnavailable,
        AttributionBasis::HeadSnapshotUnavailable,
        AttributionBasis::IdentityAmbiguous,
        AttributionBasis::RenameOrMoveMapped,
        AttributionBasis::AdjacentSurface,
        AttributionBasis::BaselineReceipt,
    ];
    assert_eq!(
        bases.map(AttributionBasis::as_str),
        [
            "same_canonical_owner",
            "same_behavior_identity",
            "same_discriminator",
            "oracle_strength_decreased",
            "oracle_strength_increased",
            "gap_state_changed",
            "unchanged_evidence",
            "base_item_absent",
            "head_item_absent",
            "base_snapshot_unavailable",
            "head_snapshot_unavailable",
            "identity_ambiguous",
            "rename_or_move_mapped",
            "adjacent_surface",
            "baseline_receipt",
        ]
    );

    let confidences = [
        ComparisonConfidence::FixtureBacked,
        ComparisonConfidence::High,
        ComparisonConfidence::Medium,
        ComparisonConfidence::Low,
        ComparisonConfidence::Unknown,
    ];
    assert_eq!(
        confidences.map(ComparisonConfidence::as_str),
        ["fixture_backed", "high", "medium", "low", "unknown"]
    );

    let gap_states = [
        GapState::Actionable,
        GapState::AlreadyObserved,
        GapState::Resolved,
        GapState::Unknown,
    ];
    assert_eq!(
        gap_states.map(GapState::as_str),
        ["actionable", "already_observed", "resolved", "unknown"]
    );

    let complete = ComparisonCoverage {
        base_items: 1,
        head_items: 1,
        matched_items: 1,
        ambiguous_items: 0,
        unknown_items: 0,
    };
    assert!(complete.is_complete());
    let incomplete = ComparisonCoverage {
        ambiguous_items: 1,
        ..complete
    };
    assert!(!incomplete.is_complete());
}

#[test]
fn unavailable_base_never_promotes_a_head_only_item() {
    let delta = compare_fixture_delta(
        "gap:pricing",
        false,
        true,
        None,
        Some(state("actionable", OracleStrength::Weak)),
    );
    assert_eq!(delta.delta_attribution, DeltaAttribution::ComparisonUnknown);
    assert_eq!(
        delta.attribution_basis,
        vec![AttributionBasis::BaseSnapshotUnavailable]
    );
    assert_eq!(delta.comparison_confidence, ComparisonConfidence::Unknown);
}

#[test]
fn fixture_rules_cover_introduced_weakened_reintroduced_and_resolved() {
    let introduced = compare_fixture_delta(
        "gap:introduced",
        true,
        true,
        None,
        Some(state("actionable", OracleStrength::Weak)),
    );
    assert_eq!(
        introduced.delta_attribution,
        DeltaAttribution::IntroducedByChange
    );

    let weakened = compare_fixture_delta(
        "gap:weakened",
        true,
        true,
        Some(state("actionable", OracleStrength::Strong)),
        Some(state("actionable", OracleStrength::Weak)),
    );
    assert_eq!(
        weakened.delta_attribution,
        DeltaAttribution::WeakenedByChange
    );
    assert!(
        weakened
            .attribution_basis
            .contains(&AttributionBasis::OracleStrengthDecreased)
    );

    let reintroduced = compare_fixture_delta(
        "gap:reintroduced",
        true,
        true,
        Some(state("resolved", OracleStrength::Strong)),
        Some(state("actionable", OracleStrength::Strong)),
    );
    assert_eq!(
        reintroduced.delta_attribution,
        DeltaAttribution::ReintroducedByChange
    );

    let resolved = compare_fixture_delta(
        "gap:resolved",
        true,
        true,
        Some(state("actionable", OracleStrength::Weak)),
        None,
    );
    assert_eq!(
        resolved.delta_attribution,
        DeltaAttribution::ResolvedByChange
    );
}

#[test]
fn remaining_comparison_branches_are_conservative_and_typed() {
    let unavailable_head = compare_fixture_delta(
        "gap:head-unavailable",
        true,
        false,
        Some(state("actionable", OracleStrength::Weak)),
        None,
    );
    assert_eq!(
        unavailable_head.delta_attribution,
        DeltaAttribution::ComparisonUnknown
    );
    assert_eq!(
        unavailable_head.attribution_basis,
        vec![AttributionBasis::HeadSnapshotUnavailable]
    );

    let oracle_increased = compare_fixture_delta(
        "gap:oracle-increased",
        true,
        true,
        Some(state("actionable", OracleStrength::Weak)),
        Some(state("actionable", OracleStrength::Strong)),
    );
    assert_eq!(
        oracle_increased.delta_attribution,
        DeltaAttribution::ResolvedByChange
    );
    assert_eq!(
        oracle_increased.attribution_basis.last(),
        Some(&AttributionBasis::OracleStrengthIncreased)
    );

    let unchanged = compare_fixture_delta(
        "gap:unchanged",
        true,
        true,
        Some(state("actionable", OracleStrength::Weak)),
        Some(state("actionable", OracleStrength::Weak)),
    );
    assert_eq!(
        unchanged.delta_attribution,
        DeltaAttribution::ChangedSurfaceExisting
    );
    assert_eq!(
        unchanged.attribution_basis.last(),
        Some(&AttributionBasis::UnchangedEvidence)
    );

    let no_items = compare_fixture_delta("gap:no-items", true, true, None, None);
    assert_eq!(
        no_items.delta_attribution,
        DeltaAttribution::ComparisonUnknown
    );
    assert_eq!(
        no_items.attribution_basis,
        vec![AttributionBasis::IdentityAmbiguous]
    );
}

#[test]
fn identity_mismatch_is_unknown_even_when_lines_would_be_adjacent() {
    let mut head = state("actionable", OracleStrength::Weak);
    head.canonical_owner = "crate::other::discount".to_string();
    let delta = compare_fixture_delta(
        "gap:ambiguous",
        true,
        true,
        Some(state("actionable", OracleStrength::Strong)),
        Some(head),
    );
    assert_eq!(delta.delta_attribution, DeltaAttribution::ComparisonUnknown);
    assert_eq!(
        delta.attribution_basis,
        vec![AttributionBasis::IdentityAmbiguous]
    );
}

#[test]
fn resolving_gap_state_without_oracle_increase_uses_gap_state_basis() {
    let delta = compare_fixture_delta(
        "gap:resolved-by-state",
        true,
        true,
        Some(state("actionable", OracleStrength::Weak)),
        Some(state("resolved", OracleStrength::Weak)),
    );
    assert_eq!(delta.delta_attribution, DeltaAttribution::ResolvedByChange);
    assert!(
        delta
            .attribution_basis
            .contains(&AttributionBasis::GapStateChanged)
    );
    assert!(
        !delta
            .attribution_basis
            .contains(&AttributionBasis::OracleStrengthIncreased)
    );
}

#[test]
fn resolved_transition_wins_over_oracle_weakening() {
    let delta = compare_fixture_delta(
        "gap:resolved-before-weakened",
        true,
        true,
        Some(state("actionable", OracleStrength::Strong)),
        Some(state("resolved", OracleStrength::Weak)),
    );
    assert_eq!(delta.delta_attribution, DeltaAttribution::ResolvedByChange);
    assert!(
        !delta
            .attribution_basis
            .contains(&AttributionBasis::OracleStrengthDecreased)
    );
}

#[test]
fn resolved_state_aliases_are_unchanged_evidence() {
    let delta = compare_fixture_delta(
        "gap:resolved-alias",
        true,
        true,
        Some(state("resolved", OracleStrength::Weak)),
        Some(state("already_observed", OracleStrength::Weak)),
    );
    assert_eq!(
        delta.delta_attribution,
        DeltaAttribution::ChangedSurfaceExisting
    );
    assert_eq!(
        delta.attribution_basis.last(),
        Some(&AttributionBasis::UnchangedEvidence)
    );
}

#[test]
fn same_identity_unknown_does_not_claim_identity_ambiguity() {
    let delta = compare_fixture_delta(
        "gap:unknown-state",
        true,
        true,
        Some(state("actionable", OracleStrength::Weak)),
        Some(state("unsupported", OracleStrength::Weak)),
    );
    assert_eq!(delta.delta_attribution, DeltaAttribution::ComparisonUnknown);
    assert_eq!(
        delta.attribution_basis,
        vec![
            AttributionBasis::SameCanonicalOwner,
            AttributionBasis::SameBehaviorIdentity,
            AttributionBasis::SameDiscriminator,
            AttributionBasis::GapStateChanged,
        ]
    );
}

#[test]
fn an_unknown_gap_on_either_side_alone_keeps_the_comparison_unknown() {
    let unknown = || Some(state(GapState::Unknown, OracleStrength::Strong));
    let known = || Some(state(GapState::Actionable, OracleStrength::Strong));
    for (base, head, basis) in [
        (None, unknown(), vec![AttributionBasis::BaseItemAbsent]),
        (unknown(), None, vec![AttributionBasis::HeadItemAbsent]),
    ] {
        let delta = compare_fixture_delta("gap:one", true, true, base, head);
        assert_eq!(delta.delta_attribution, DeltaAttribution::ComparisonUnknown);
        assert_eq!(delta.comparison_confidence, ComparisonConfidence::Unknown);
        assert_eq!(delta.attribution_basis, basis);
    }
    // Control: the same shapes with a known gap state are attributed.
    let introduced = compare_fixture_delta("gap:one", true, true, None, known());
    assert_eq!(
        introduced.delta_attribution,
        DeltaAttribution::IntroducedByChange
    );
    let resolved = compare_fixture_delta("gap:one", true, true, known(), None);
    assert_eq!(
        resolved.delta_attribution,
        DeltaAttribution::ResolvedByChange
    );
    // One unknown side beside a known side of the same identity.
    for (base, head) in [(unknown(), known()), (known(), unknown())] {
        let delta = compare_fixture_delta("gap:one", true, true, base, head);
        assert_eq!(delta.delta_attribution, DeltaAttribution::ComparisonUnknown);
        assert_eq!(delta.comparison_confidence, ComparisonConfidence::Unknown);
    }
}
