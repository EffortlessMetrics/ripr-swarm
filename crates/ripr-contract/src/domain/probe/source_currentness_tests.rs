use super::{SOURCE_CURRENTNESS_VALUES, SourceCurrentness};

#[test]
fn source_currentness_labels_are_the_controlled_vocabulary() {
    // The wire form is pinned where JSON is allowed to be known
    // (`app::check_artifact` tests); here the stable labels themselves
    // are the contract.
    for (value, label) in [
        (SourceCurrentness::CandidateCurrent, "candidate_current"),
        (SourceCurrentness::BaseDeleted, "base_deleted"),
        (SourceCurrentness::MovedOrRenamed, "moved_or_renamed"),
        (SourceCurrentness::UnresolvedSubject, "unresolved_subject"),
    ] {
        assert_eq!(value.as_str(), label);
        assert!(SOURCE_CURRENTNESS_VALUES.contains(&label));
    }
}
