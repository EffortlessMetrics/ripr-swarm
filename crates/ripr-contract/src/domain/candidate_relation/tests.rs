use super::*;

#[test]
fn producer_backed_relations_are_preferred() {
    assert!(CandidateRelation::DirectOwnerCall.is_producer_backed());
    assert!(CandidateRelation::EstablishedOneHopHelperChain.is_producer_backed());
    assert!(CandidateRelation::EstablishedEntrypointRelation.is_producer_backed());
    assert!(CandidateRelation::ExistingRequirementEvidenceEdge.is_producer_backed());
}

#[test]
fn context_only_relations_are_never_preferred() {
    assert!(CandidateRelation::FileProximityOnly.is_context_only());
    assert!(CandidateRelation::TokenCoincidenceOnly.is_context_only());
    assert!(CandidateRelation::OpaqueHelperOrMacro.is_context_only());
    assert!(CandidateRelation::Unknown.is_context_only());
}

#[test]
fn producer_and_context_are_mutually_exclusive() {
    for relation in [
        CandidateRelation::DirectOwnerCall,
        CandidateRelation::EstablishedOneHopHelperChain,
        CandidateRelation::EstablishedEntrypointRelation,
        CandidateRelation::EstablishedFixtureOrGoldenOwner,
        CandidateRelation::ExistingRequirementEvidenceEdge,
        CandidateRelation::ConfiguredStaticCheckerRule,
        CandidateRelation::FileProximityOnly,
        CandidateRelation::TokenCoincidenceOnly,
        CandidateRelation::OpaqueHelperOrMacro,
        CandidateRelation::Unknown,
    ] {
        assert!(
            relation.is_producer_backed() != relation.is_context_only(),
            "{relation:?} must be either producer-backed or context-only, not both or neither"
        );
    }
}

#[test]
fn as_str_round_trips() {
    for relation in [
        CandidateRelation::DirectOwnerCall,
        CandidateRelation::TokenCoincidenceOnly,
        CandidateRelation::Unknown,
    ] {
        let wire = relation.as_str();
        assert!(!wire.is_empty());
        assert!(wire.chars().all(|c| c.is_ascii_lowercase() || c == '_'));
    }
}

#[test]
fn relation_reason_maps_producer_backed_to_eligible_channels() {
    assert_eq!(
        RelationReason::DirectOwnerCall.candidate_relation(),
        CandidateRelation::DirectOwnerCall
    );
    assert!(
        RelationReason::DirectOwnerCall
            .candidate_relation()
            .is_producer_backed()
    );
    assert_eq!(
        RelationReason::HelperOwnerCall.candidate_relation(),
        CandidateRelation::EstablishedOneHopHelperChain
    );
    assert_eq!(
        RelationReason::FixtureOwnerAffinity.candidate_relation(),
        CandidateRelation::Unknown
    );
    assert!(
        RelationReason::FixtureOwnerAffinity
            .candidate_relation()
            .is_context_only()
    );
    assert_eq!(
        RelationReason::ReExportChainFollowed.candidate_relation(),
        CandidateRelation::DirectOwnerCall
    );
}

#[test]
fn relation_reason_maps_proximity_to_context_only() {
    for reason in [
        RelationReason::SameTestFile,
        RelationReason::SameModule,
        RelationReason::WeakTokenSubstring,
        RelationReason::OwnerNamedTest,
    ] {
        assert!(
            reason.candidate_relation().is_context_only(),
            "{reason:?} must stay context-only for candidate discovery"
        );
    }
}

#[test]
fn every_relation_has_its_own_stable_wire_word() {
    let expected = [
        (CandidateRelation::DirectOwnerCall, "direct_owner_call"),
        (
            CandidateRelation::EstablishedOneHopHelperChain,
            "established_one_hop_helper_chain",
        ),
        (
            CandidateRelation::EstablishedEntrypointRelation,
            "established_entrypoint_relation",
        ),
        (
            CandidateRelation::EstablishedFixtureOrGoldenOwner,
            "established_fixture_or_golden_owner",
        ),
        (
            CandidateRelation::ExistingRequirementEvidenceEdge,
            "existing_requirement_evidence_edge",
        ),
        (
            CandidateRelation::ConfiguredStaticCheckerRule,
            "configured_static_checker_rule",
        ),
        (CandidateRelation::FileProximityOnly, "file_proximity_only"),
        (
            CandidateRelation::TokenCoincidenceOnly,
            "token_coincidence_only",
        ),
        (
            CandidateRelation::OpaqueHelperOrMacro,
            "opaque_helper_or_macro",
        ),
        (CandidateRelation::Unknown, "unknown"),
    ];
    for (relation, word) in expected {
        assert_eq!(relation.as_str(), word, "{relation:?}");
    }
}
