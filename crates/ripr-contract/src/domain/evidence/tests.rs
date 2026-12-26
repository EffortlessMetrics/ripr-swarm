use super::{
    Confidence, OracleKind, OracleStrength, RelationConfidence, RelationReason, StageEvidence,
    StageState,
};

#[test]
fn oracle_kind_labels_are_stable_contract_terms() {
    let cases = [
        (OracleKind::ExactValue, "exact_value"),
        (OracleKind::ExactErrorVariant, "exact_error_variant"),
        (OracleKind::WholeObjectEquality, "whole_object_equality"),
        (OracleKind::Snapshot, "snapshot"),
        (OracleKind::RelationalCheck, "relational_check"),
        (OracleKind::BroadError, "broad_error"),
        (OracleKind::SmokeOnly, "smoke_only"),
        (OracleKind::MockExpectation, "mock_expectation"),
        (OracleKind::GuardedResultMatch, "guarded_result_match"),
        (OracleKind::Unknown, "unknown"),
    ];

    for (kind, label) in cases {
        assert_eq!(kind.as_str(), label);
    }
}

#[test]
fn oracle_strength_labels_and_ranks_are_stable_contract_terms() {
    let cases = [
        (OracleStrength::Strong, "strong", 5),
        (OracleStrength::Medium, "medium", 4),
        (OracleStrength::Weak, "weak", 3),
        (OracleStrength::Smoke, "smoke", 2),
        (OracleStrength::Unknown, "unknown", 1),
        (OracleStrength::None, "none", 0),
    ];

    for (strength, label, rank) in cases {
        assert_eq!(strength.as_str(), label);
        assert_eq!(strength.rank(), rank);
    }
}

#[test]
fn stage_state_and_confidence_labels_are_stable_contract_terms() {
    let stage_states = [
        (StageState::Yes, "yes"),
        (StageState::Weak, "weak"),
        (StageState::No, "no"),
        (StageState::Unknown, "unknown"),
        (StageState::Opaque, "opaque"),
        (StageState::NotApplicable, "not_applicable"),
    ];
    for (state, label) in stage_states {
        assert_eq!(state.as_str(), label);
    }

    let confidences = [
        (Confidence::High, "high"),
        (Confidence::Medium, "medium"),
        (Confidence::Low, "low"),
        (Confidence::Unknown, "unknown"),
    ];
    for (confidence, label) in confidences {
        assert_eq!(confidence.as_str(), label);
    }
}

#[test]
fn stage_evidence_new_sets_all_fields() {
    let evidence = StageEvidence::new(StageState::Weak, Confidence::Medium, "summary");
    assert_eq!(evidence.state, StageState::Weak);
    assert_eq!(evidence.confidence, Confidence::Medium);
    assert_eq!(evidence.summary, "summary");
}

#[test]
fn relation_reason_labels_are_stable_contract_terms() {
    let cases = [
        (RelationReason::DirectOwnerCall, "direct_owner_call"),
        (RelationReason::HelperOwnerCall, "helper_owner_call"),
        (
            RelationReason::AssertionTargetAffinity,
            "assertion_target_affinity",
        ),
        (RelationReason::SameTestFile, "same_test_file"),
        (RelationReason::SameModule, "same_module"),
        (RelationReason::OwnerNamedTest, "owner_named_test"),
        (RelationReason::ImportPathAffinity, "import_path_affinity"),
        (
            RelationReason::FixtureOwnerAffinity,
            "fixture_owner_affinity",
        ),
        (RelationReason::WeakTokenSubstring, "weak_token_substring"),
        (
            RelationReason::ReExportChainFollowed,
            "re_export_chain_followed",
        ),
        (RelationReason::SeamCalleeCall, "seam_callee_call"),
    ];
    for (reason, label) in cases {
        assert_eq!(reason.as_str(), label);
    }
}

#[test]
fn relation_confidence_labels_are_stable_contract_terms() {
    let cases = [
        (RelationConfidence::High, "high"),
        (RelationConfidence::Medium, "medium"),
        (RelationConfidence::Low, "low"),
        (RelationConfidence::Opaque, "opaque"),
    ];
    for (confidence, label) in cases {
        assert_eq!(confidence.as_str(), label);
    }
}

#[test]
fn only_owner_calls_establish_reach_and_assertion_affinity_only_without_a_function() {
    for reason in [
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
        RelationReason::ReExportChainFollowed,
    ] {
        assert!(reason.establishes_reach(true), "{reason:?}");
        assert!(reason.establishes_reach(false), "{reason:?}");
    }
    assert!(!RelationReason::AssertionTargetAffinity.establishes_reach(true));
    assert!(RelationReason::AssertionTargetAffinity.establishes_reach(false));
    for reason in [
        RelationReason::SameTestFile,
        RelationReason::SameModule,
        RelationReason::OwnerNamedTest,
        RelationReason::ImportPathAffinity,
        RelationReason::FixtureOwnerAffinity,
        RelationReason::WeakTokenSubstring,
        RelationReason::SeamCalleeCall,
    ] {
        assert!(!reason.establishes_reach(true), "{reason:?}");
        assert!(!reason.establishes_reach(false), "{reason:?}");
    }
}

const ALL_REASONS: [RelationReason; 11] = [
    RelationReason::DirectOwnerCall,
    RelationReason::HelperOwnerCall,
    RelationReason::AssertionTargetAffinity,
    RelationReason::SameTestFile,
    RelationReason::SameModule,
    RelationReason::OwnerNamedTest,
    RelationReason::ImportPathAffinity,
    RelationReason::FixtureOwnerAffinity,
    RelationReason::WeakTokenSubstring,
    RelationReason::ReExportChainFollowed,
    RelationReason::SeamCalleeCall,
];

/// Only a captured path to running the owner is reach; an assertion
/// affinity counts only for an owner with no function body.
#[test]
fn only_call_paths_establish_reach_for_a_function_owner() {
    let reach_for = |owner_is_function: bool| -> Vec<&str> {
        ALL_REASONS
            .iter()
            .filter(|reason| reason.establishes_reach(owner_is_function))
            .map(|reason| reason.as_str())
            .collect()
    };
    assert_eq!(
        reach_for(true),
        [
            "direct_owner_call",
            "helper_owner_call",
            "re_export_chain_followed"
        ]
    );
    assert_eq!(
        reach_for(false),
        [
            "direct_owner_call",
            "helper_owner_call",
            "assertion_target_affinity",
            "re_export_chain_followed"
        ]
    );
}

#[test]
fn proximity_only_reasons_are_file_module_or_token_nearness() {
    let proximity: Vec<&str> = ALL_REASONS
        .iter()
        .filter(|reason| reason.is_proximity_only())
        .map(|reason| reason.as_str())
        .collect();
    assert_eq!(
        proximity,
        ["same_test_file", "same_module", "weak_token_substring"]
    );
    for reason in ALL_REASONS {
        assert!(
            !(reason.is_proximity_only() && reason.establishes_reach(false)),
            "{} cannot be both proximity and reach",
            reason.as_str()
        );
    }
}

/// Sorting by priority puts owner-execution signals first, the owner-named
/// test above file proximity, a seam callee call below every owner-anchored
/// signal, and token substrings last; import affinity and a followed
/// re-export chain tie.
#[test]
fn relation_reasons_sort_strongest_first() {
    let mut reasons = ALL_REASONS;
    reasons.sort_by_key(|reason| (reason.priority(), reason.as_str()));
    let order: Vec<&str> = reasons.iter().map(|reason| reason.as_str()).collect();
    assert_eq!(
        order,
        [
            "direct_owner_call",
            "helper_owner_call",
            "assertion_target_affinity",
            "owner_named_test",
            "same_module",
            "same_test_file",
            "import_path_affinity",
            "re_export_chain_followed",
            "fixture_owner_affinity",
            "seam_callee_call",
            "weak_token_substring",
        ]
    );
    assert_eq!(
        RelationReason::ImportPathAffinity.priority(),
        RelationReason::ReExportChainFollowed.priority()
    );
    let mut priorities: Vec<u8> = ALL_REASONS.iter().map(|reason| reason.priority()).collect();
    priorities.sort_unstable();
    priorities.dedup();
    assert_eq!(priorities.len(), ALL_REASONS.len() - 1, "exactly one tie");
}

#[test]
fn relation_confidence_ranks_sort_highest_first() {
    let mut ranked = [
        RelationConfidence::Opaque,
        RelationConfidence::Low,
        RelationConfidence::High,
        RelationConfidence::Medium,
    ];
    ranked.sort_by_key(|confidence| confidence.rank());
    assert_eq!(
        ranked,
        [
            RelationConfidence::High,
            RelationConfidence::Medium,
            RelationConfidence::Low,
            RelationConfidence::Opaque,
        ]
    );
    assert_eq!(RelationConfidence::High.rank(), 0);
    assert_eq!(RelationConfidence::Opaque.rank(), 3);
}
