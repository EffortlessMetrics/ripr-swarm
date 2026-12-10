use super::SourceCurrentness;

#[test]
fn only_proven_candidate_currentness_permits_action() {
    // RIPR-SPEC-0152: the single eligibility authority. Class and
    // severity never upgrade a non-current finding.
    for (value, eligible) in [
        (SourceCurrentness::CandidateCurrent, true),
        (SourceCurrentness::BaseDeleted, false),
        (SourceCurrentness::MovedOrRenamed, false),
        (SourceCurrentness::UnresolvedSubject, false),
    ] {
        assert_eq!(value.permits_candidate_action(), eligible, "{value:?}");
    }
}

#[test]
fn delta_rule_resolves_head_side_probes_only() {
    use SourceCurrentness::{BaseDeleted, CandidateCurrent, UnresolvedSubject};
    assert_eq!(
        SourceCurrentness::from_probe_delta(None, Some("head text")),
        CandidateCurrent
    );
    assert_eq!(
        SourceCurrentness::from_probe_delta(Some("base"), Some("head")),
        CandidateCurrent
    );
    assert_eq!(
        SourceCurrentness::from_probe_delta(None, None),
        UnresolvedSubject
    );
    // The delta-only helper never claims base_deleted: removed-only
    // probes need the diff-level resolver with movement evidence.
    assert_eq!(
        SourceCurrentness::from_probe_delta(Some("base"), None),
        UnresolvedSubject
    );
    assert_ne!(
        SourceCurrentness::from_probe_delta(Some("base"), None),
        BaseDeleted
    );
}
