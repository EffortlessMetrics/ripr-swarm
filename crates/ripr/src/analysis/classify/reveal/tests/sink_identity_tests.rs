use super::*;

#[test]
fn sink_identity_proximity_cannot_supply_yes_but_direct_and_helper_can() {
    let probe = owned_probe(
        ProbeFamily::Predicate,
        "current.status == recorded.status",
        "decision",
    );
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
        let (_, unrelated, _) = reveal_evidence(&probe, &[(&exact, reason)]);
        assert_eq!(unrelated.state, StageState::Weak);
        let bound = test_with_assertions(
            "owner_result",
            vec![oracle(
                "assert!(decision());",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        );
        let (_, discriminate, _) = reveal_evidence(&probe, &[(&bound, reason)]);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{reason:?}: {discriminate:?}"
        );
    }
}

#[test]
fn sink_identity_equal_strength_bound_oracle_wins_in_either_order() {
    let probe = owned_probe(ProbeFamily::Predicate, "status == expected", "decision");
    let exact = test_with_assertions(
        "status_observation",
        vec![oracle(
            "assert_eq!(status, expected);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let bound = test_with_assertions(
        "owner_result",
        vec![oracle(
            "assert!(decision());",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    for related in [
        vec![
            (&exact, RelationReason::SameTestFile),
            (&bound, RelationReason::DirectOwnerCall),
        ],
        vec![
            (&bound, RelationReason::DirectOwnerCall),
            (&exact, RelationReason::SameTestFile),
        ],
    ] {
        let (_, discriminate, _) = reveal_evidence_proximity_reach(&probe, &related, &|_| true);
        assert_eq!(discriminate.state, StageState::Yes, "{discriminate:?}");
    }
}

#[test]
fn sink_identity_return_delta_rejects_shared_tokens_and_retains_changed_and_no_before_controls() {
    let mut probe = owned_probe(
        ProbeFamily::ReturnValue,
        "\"verifies catalog consistency\"",
        "description",
    );
    probe.before = Some("\"checks catalog consistency\"".to_string());
    let shared = test_with_assertions(
        "catalog_shape",
        vec![oracle(
            "assert_eq!(catalog.len(), 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let exact = test_with_assertions(
        "description_text",
        vec![oracle(
            "assert_eq!(description(), \"verifies catalog consistency\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&shared, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "shared: {discriminate:?}"
    );
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&exact, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "changed: {discriminate:?}"
    );
    probe.before = None;
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&shared, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "unrelated no-before: {discriminate:?}"
    );
    let (_, observed_no_before, _) =
        reveal_evidence(&probe, &[(&exact, RelationReason::DirectOwnerCall)]);
    assert_eq!(observed_no_before.state, StageState::Yes);
}

#[test]
fn sink_identity_return_delta_cannot_borrow_a_weaker_oracles_changed_token() {
    let mut probe = owned_probe(
        ProbeFamily::ReturnValue,
        "\"verifies catalog consistency\"",
        "description",
    );
    probe.before = Some("\"checks catalog consistency\"".to_string());
    let shared = test_with_assertions(
        "catalog_shape",
        vec![oracle(
            "assert_eq!(catalog.len(), 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let weak_changed = test_with_assertions(
        "description_mentions_change",
        vec![oracle(
            "assert!(description.contains(\"verifies\"));",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        )],
    );
    for related in [
        vec![
            (&shared, RelationReason::DirectOwnerCall),
            (&weak_changed, RelationReason::DirectOwnerCall),
        ],
        vec![
            (&weak_changed, RelationReason::DirectOwnerCall),
            (&shared, RelationReason::DirectOwnerCall),
        ],
    ] {
        let (_, discriminate, _) = reveal_evidence(&probe, &related);
        assert_eq!(discriminate.state, StageState::Weak, "{discriminate:?}");
    }
}

#[test]
fn sink_identity_real_parser_discarded_return_cannot_lend_identity_to_another_assertion()
-> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let mut probe = owned_probe(
        ProbeFamily::ReturnValue,
        "\"verifies catalog\".to_string()",
        "description",
    );
    probe.before = Some("\"checks catalog\".to_string()".into());
    for (assertions, expected) in [
        ("assert_eq!(other, \"verifies catalog\");", StageState::Weak),
        (
            "assert_eq!(description(), \"verifies catalog\");",
            StageState::Yes,
        ),
        (
            "assert_eq!(other, \"verifies catalog\"); assert_eq!(description(), \"verifies catalog\");",
            StageState::Yes,
        ),
        (
            "assert_eq!(description(), \"verifies catalog\"); assert_eq!(other, \"verifies catalog\");",
            StageState::Yes,
        ),
        // This parser-only harness has no indexed return pin. The workspace
        // integration control separately requires this genuine binding exposed.
        (
            "let result = description(); assert_eq!(result, \"verifies catalog\");",
            StageState::Weak,
        ),
    ] {
        let source = format!(
            "pub fn description() -> String {{ \"verifies catalog\".into() }}\n#[test] fn checks_text() {{ let _ = description(); let other = \"verifies catalog\"; {assertions} }}"
        );
        let facts = RaRustSyntaxAdapter.summarize_file(&PathBuf::from("src/lib.rs"), &source)?;
        assert!(!facts.used_lexical_fallback);
        let test = facts.tests.first().ok_or("parsed test missing")?;
        assert!(!test.assertions.is_empty());
        assert!(test.calls.iter().any(|call| call.name == "description"));
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(test, RelationReason::DirectOwnerCall)]);
        assert_eq!(
            discriminate.state, expected,
            "{assertions}: {discriminate:?}"
        );
    }
    Ok(())
}

/// #12010: the sink-level evidence check reads the same expression the oracle
/// strength reads. A path-qualified free call, an exact comparison over the
/// call and a `matches!` scrutinee over the call each observe the call's
/// result and keep the identity their strength earned. A nested call, a
/// method call, an associated call and a name that is not a call observe
/// nothing of the owner and keep no identity.
#[test]
fn sink_identity_reads_the_owner_call_through_its_qualified_and_compared_spellings() {
    for operand in [
        "discount(100)",
        "crate::discount(100)",
        "demo::discount(100)",
        "discount(100) == 90",
        "90 == discount(100)",
        "matches!(discount(100), 90)",
    ] {
        assert!(operand_reads_owner_call(operand, "discount"), "{operand}");
    }
    for operand in [
        "wrap(discount(100))",
        "order.discount(100)",
        "Builder::discount(100)",
        "discount_field",
        "other_value == 90",
        "matches!(Some(discount(100)), Some(_))",
    ] {
        assert!(!operand_reads_owner_call(operand, "discount"), "{operand}");
    }
}

/// RIPR-SPEC-0094 (#6297, #7063): a same-file or same-module test that the
/// index shows may run the owner keeps the sink identity its confirmation
/// relies on. Proximity with no reach evidence stays unresolved, so the
/// #12010 identity cap still withholds it.
#[test]
fn sink_identity_proximity_with_reach_evidence_keeps_its_identity() {
    let probe = owned_probe(
        ProbeFamily::Predicate,
        "current.status == recorded.status",
        "decision",
    );
    // The oracle reads a record field; it does not call the owner, so reach
    // evidence alone is not a binding and the identity stays unresolved.
    let unbound = test_with_assertions(
        "status_observation",
        vec![oracle(
            "assert_eq!(record.status, \"terminal\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    // The oracle calls the owner, so it binds the owner result itself.
    let bound = test_with_assertions(
        "owner_result",
        vec![oracle(
            "assert!(decision());",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    for reason in [RelationReason::SameTestFile, RelationReason::SameModule] {
        let (_, unresolved, _) =
            reveal_evidence_proximity_reach(&probe, &[(&unbound, reason)], &|_| false);
        assert_eq!(
            unresolved.state,
            StageState::Weak,
            "{reason:?} without reach evidence: {unresolved:?}"
        );
        assert!(
            unresolved.summary.contains("identity_unresolved"),
            "{reason:?} without reach evidence: {unresolved:?}"
        );

        let (_, still_unresolved, _) =
            reveal_evidence_proximity_reach(&probe, &[(&unbound, reason)], &|_| true);
        assert_eq!(
            still_unresolved.state,
            StageState::Weak,
            "{reason:?} with reach evidence: {still_unresolved:?}"
        );
        assert!(
            still_unresolved.summary.contains("identity_unresolved"),
            "{reason:?} with reach evidence: {still_unresolved:?}"
        );

        let (_, resolved, _) =
            reveal_evidence_proximity_reach(&probe, &[(&bound, reason)], &|_| true);
        assert_eq!(
            resolved.state,
            StageState::Yes,
            "{reason:?} with reach evidence: {resolved:?}"
        );
        assert!(
            !resolved.summary.contains("identity_unresolved"),
            "{reason:?} with reach evidence: {resolved:?}"
        );
    }
}
