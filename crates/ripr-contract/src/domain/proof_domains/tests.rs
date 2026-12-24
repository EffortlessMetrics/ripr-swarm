use super::*;

#[test]
fn every_feedback_reason_has_its_contract_judgment_and_note_rule() {
    for &reason in REASONS {
        assert_eq!(reason.judgment(), expected_judgment(reason), "{reason:?}");
        assert_eq!(reason.requires_note(), reason == FeedbackReason::Other);
    }
    assert_eq!(FeedbackReason::all().as_slice(), REASONS);
}

#[test]
fn every_result_state_claims_exactly_its_contract_satisfaction() {
    for &state in RESULT_STATES {
        assert_eq!(
            state.claims_satisfaction(),
            expected_satisfaction(state),
            "{state:?}"
        );
    }
}

#[test]
fn symbolic_domains_are_nonempty_and_unique() {
    fn check<T: PartialEq + std::fmt::Debug>(values: &[T]) {
        assert!(!values.is_empty());
        for (index, value) in values.iter().enumerate() {
            assert!(!values[..index].contains(value), "duplicate {value:?}");
        }
    }
    check(GAP_STATES);
    check(ORACLES);
    check(RESULT_STATES);
    check(OUTCOMES);
    check(CURRENTNESS);
    check(FAMILIES);
    check(CLASSES);
    check(JUDGMENTS);
    check(REASONS);
}
