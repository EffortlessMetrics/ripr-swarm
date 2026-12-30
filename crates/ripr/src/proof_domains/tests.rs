#![cfg(not(ripr_lib_test_skip = "proof_domains"))]
use super::*;
use crate::domain::repair_card_route_exposable;

#[test]
fn constructor_domains_are_nonempty_and_unique() {
    fn check<T: PartialEq + std::fmt::Debug>(values: &[T]) {
        assert!(!values.is_empty());
        for (index, value) in values.iter().enumerate() {
            assert!(!values[..index].contains(value), "duplicate {value:?}");
        }
    }
    check(EVIDENCE_STATES);
    check(GATE_MODES);
    check(FIX_INSTRUCTION_STATES);
}

#[test]
fn actionability_matches_the_literal_constructor_predicate() {
    for &state in EVIDENCE_STATES {
        assert_eq!(state.is_actionable(), state == EvidenceState::Actionable);
    }
}

#[test]
fn repair_route_requires_ready_instruction_and_readiness() {
    for &instruction in FIX_INSTRUCTION_STATES {
        for repair_ready in [false, true] {
            assert_eq!(
                repair_card_route_exposable(instruction, repair_ready),
                instruction == FixInstructionState::FixSiteReady && repair_ready
            );
        }
    }
}
