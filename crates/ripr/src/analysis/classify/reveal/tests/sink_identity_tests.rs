use super::*;

#[test]
fn sink_identity_proximity_cannot_supply_yes_but_direct_and_helper_can() {
    let probe = probe(ProbeFamily::Predicate, "current.status == recorded.status");
    let exact = test_with_assertions(
        "other_status_is_terminal",
        vec![oracle(
            "assert_eq!(record.status, \"terminal\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    for reason in [RelationReason::SameTestFile, RelationReason::SameModule] {
        let (_, discriminate, _) = reveal_evidence(&probe, &[(&exact, reason)]);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{reason:?}: {discriminate:?}"
        );
        assert!(discriminate.summary.contains("identity_unresolved"));
    }
    for reason in [
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
    ] {
        let (_, discriminate, _) = reveal_evidence(&probe, &[(&exact, reason)]);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{reason:?}: {discriminate:?}"
        );
    }
}

#[test]
fn sink_identity_equal_strength_bound_oracle_wins_in_either_order() {
    let probe = probe(ProbeFamily::Predicate, "status == expected");
    let exact = |name: &str| {
        test_with_assertions(
            name,
            vec![oracle(
                "assert_eq!(status, expected);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        )
    };
    let nearby = exact("nearby_status_observation");
    let bound = exact("owner_status_observation");
    // An import-path relation carries no sink identity (a proximity sibling
    // beside a reaching test is not matched at all), so the tie must go to
    // the direct-call oracle whichever is related first.
    for related in [
        vec![
            (&nearby, RelationReason::ImportPathAffinity),
            (&bound, RelationReason::DirectOwnerCall),
        ],
        vec![
            (&bound, RelationReason::DirectOwnerCall),
            (&nearby, RelationReason::ImportPathAffinity),
        ],
    ] {
        let (_, discriminate, _) = reveal_evidence(&probe, &related);
        assert_eq!(discriminate.state, StageState::Yes, "{discriminate:?}");
    }
}

/// #12010 (public ripr #1751): discrimination binds in ONE oracle. An
/// assertion on the owner's result that names no changed token carries
/// identity and strength without a change reference; an assertion that
/// quotes the changed token on another value carries a change reference
/// without identity (here, a test related only by import-path affinity). Neither
/// would notice the change alone, so together they must withhold in either
/// order. An oracle that binds all three keeps its credit beside either half.
/// This separates the rule from a variant that keeps either property once any
/// equal-strength oracle supplied it.
#[test]
fn sink_identity_split_across_oracles_cannot_combine_identity_and_change_reference() {
    let mut probe = owned_probe(
        ProbeFamily::ReturnValue,
        "\"verifies catalog consistency\"",
        "description",
    );
    probe.before = Some("\"checks catalog consistency\"".to_string());
    let identity_oracle = || {
        oracle(
            "assert_eq!(description(), expected);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )
    };
    let change_oracle = || {
        oracle(
            "assert_eq!(label, \"verifies catalog consistency\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )
    };
    let bound_oracle = || {
        oracle(
            "assert_eq!(description(), \"verifies catalog consistency\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )
    };
    let identity = test_with_assertions("owner_result", vec![identity_oracle()]);
    let change = test_with_assertions("label_text", vec![change_oracle()]);
    let bound = test_with_assertions("description_text", vec![bound_oracle()]);
    let reason = RelationReason::DirectOwnerCall;
    let near = RelationReason::ImportPathAffinity;

    // Each half alone withholds, for its own reason.
    let (_, alone, _) = reveal_evidence(&probe, &[(&identity, reason)]);
    assert_eq!(alone.state, StageState::Weak, "identity alone: {alone:?}");
    let (_, alone, _) = reveal_evidence(&probe, &[(&change, near)]);
    assert_eq!(alone.state, StageState::Weak, "change alone: {alone:?}");
    assert!(alone.summary.contains("identity_unresolved"), "{alone:?}");

    // Split across two tests, both orders.
    for related in [
        vec![(&identity, reason), (&change, near)],
        vec![(&change, near), (&identity, reason)],
    ] {
        let (_, split, _) = reveal_evidence(&probe, &related);
        assert_eq!(split.state, StageState::Weak, "two tests: {split:?}");
    }
    // Positive control: a single bound oracle keeps Yes beside either half.
    for related in [
        vec![(&bound, reason)],
        vec![(&identity, reason), (&bound, reason)],
        vec![(&bound, reason), (&identity, reason)],
        vec![(&change, near), (&bound, reason)],
        vec![(&bound, reason), (&change, near)],
    ] {
        let (_, credited, _) = reveal_evidence(&probe, &related);
        assert_eq!(credited.state, StageState::Yes, "bound: {credited:?}");
    }
}
