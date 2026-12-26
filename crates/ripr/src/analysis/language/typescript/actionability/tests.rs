#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use crate::domain::DiscriminatorShape;
use std::collections::HashSet;

fn sample_missing_discriminator() -> MissingDiscriminatorFact {
    MissingDiscriminatorFact {
        value: "amount == threshold".to_string(),
        reason: "missing exact boundary".to_string(),
        flow_sink: None,
        shape: DiscriminatorShape::Boundary,
        drafted_boundary: None,
    }
}

#[test]
fn private_member_unknown_maps_to_non_actionable_unknown_state() {
    let actionability = typescript_actionability_for(
        &ExposureClass::StaticUnknown,
        None,
        false,
        &[],
        None,
        "related test",
        true,
    );
    assert_eq!(actionability.category, "private_member_reach_unknown");
    assert_eq!(
        EvidenceState::parse(actionability.gap_state),
        Some(EvidenceState::Unknown)
    );
    assert!(!EvidenceState::Unknown.is_actionable());
}

#[test]
fn private_member_unknown_wins_over_incomplete_packet_branch() {
    let fact = sample_missing_discriminator();
    let actionability = typescript_actionability_for(
        &ExposureClass::StaticUnknown,
        None,
        true,
        std::slice::from_ref(&fact),
        None,
        "related test",
        true,
    );
    assert_eq!(actionability.category, "private_member_reach_unknown");
    assert_eq!(
        EvidenceState::parse(actionability.gap_state),
        Some(EvidenceState::Unknown)
    );
    assert!(!EvidenceState::Unknown.is_actionable());
}

#[test]
fn incomplete_repair_packet_when_discriminators_present() {
    let fact = sample_missing_discriminator();
    let actionability = typescript_actionability_for(
        &ExposureClass::StaticUnknown,
        None,
        true,
        std::slice::from_ref(&fact),
        None,
        "related test",
        false,
    );
    assert_eq!(actionability.category, "incomplete_repair_packet");
    assert_eq!(
        EvidenceState::parse(actionability.gap_state),
        Some(EvidenceState::Unknown)
    );
    assert!(!EvidenceState::Unknown.is_actionable());
    assert!(!actionability.missing_fields.is_empty());
}

#[test]
fn every_returnable_gap_state_is_an_evidence_state_word() {
    let limit = TypeScriptStaticLimit {
        kind: StaticLimitKind::DynamicDispatch,
        evidence: Vec::new(),
        missing: String::new(),
        repair_route: "Repair route: resolve the dispatch.".to_string(),
    };
    let one_fact = sample_missing_discriminator();
    let mut categories = HashSet::new();
    for class in ExposureClass::ALL {
        for static_limit in [None, Some(&limit)] {
            for owner_call in [false, true] {
                for private_member in [false, true] {
                    for missing_discriminators in [&[][..], std::slice::from_ref(&one_fact)] {
                        let actionability = typescript_actionability_for(
                            &class,
                            static_limit,
                            owner_call,
                            missing_discriminators,
                            None,
                            "related test",
                            private_member,
                        );
                        categories.insert(actionability.category);
                        let gap_state = actionability.gap_state;
                        assert!(
                            EvidenceState::parse(gap_state).is_some(),
                            "gap_state `{gap_state}` for {class:?} is outside EvidenceState",
                        );
                        assert!(
                            !EvidenceState::is_actionable_word(gap_state),
                            "gap_state `{gap_state}` for {class:?} must not be actionable",
                        );
                    }
                }
            }
        }
    }
    for required in [
        "private_member_reach_unknown",
        "missing_target_shape",
        "incomplete_repair_packet",
    ] {
        assert!(
            categories.contains(required),
            "drift guard sweep must exercise `{required}`"
        );
    }
}

#[test]
fn unknown_boundary_input_does_not_describe_a_property_fallback() {
    let fact = sample_missing_discriminator();
    let result = typescript_actionability_for(
        &ExposureClass::InfectionUnknown,
        None,
        true,
        std::slice::from_ref(&fact),
        None,
        "related test",
        false,
    );
    assert_eq!(result.category, "incomplete_repair_packet");
    assert!(!result.missing_summary().contains("fallback"));
}
