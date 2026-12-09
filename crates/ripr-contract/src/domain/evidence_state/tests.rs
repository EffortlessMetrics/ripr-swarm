use super::*;

#[test]
fn consumer_states_keep_the_existing_words_and_actionability_boundary() {
    let cases = [
        (EvidenceState::Actionable, "actionable"),
        (EvidenceState::AlreadyObserved, "already_observed"),
        (EvidenceState::InternalOnly, "internal_only"),
        (EvidenceState::StaticLimitation, "static_limitation"),
        (EvidenceState::Unknown, "unknown"),
    ];
    for (state, wire) in cases {
        assert_eq!(state.as_str(), wire);
        assert_eq!(EvidenceState::parse(wire), Some(state));
    }
    assert_eq!(EvidenceState::parse("Actionable"), None);
    assert_eq!(EvidenceState::parse(""), None);
    assert!(EvidenceState::is_actionable_word("actionable"));
    assert!(!EvidenceState::is_actionable_word("already_observed"));
    assert!(!EvidenceState::is_actionable_word("actionable "));
    assert!(EvidenceState::Actionable.is_actionable());
    assert!(!EvidenceState::Unknown.is_actionable());
    assert!(!EvidenceState::StaticLimitation.is_actionable());
}
