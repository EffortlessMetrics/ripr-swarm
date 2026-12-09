#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

#[test]
fn classification_follows_observed_state_in_order() {
    use AnalysisAttemptState::{Cancelled, Failed, Queued, Running, Stopped, Succeeded};
    assert_eq!(
        classify_unanalyzed_file(false, Running, true),
        UnanalyzedFileCause::NotOnDisk
    );
    for state in [Queued, Running] {
        assert_eq!(
            classify_unanalyzed_file(true, state, true),
            UnanalyzedFileCause::AttemptInProgress
        );
    }
    for state in [Failed, Succeeded, Stopped] {
        assert_eq!(
            classify_unanalyzed_file(true, state, true),
            UnanalyzedFileCause::SnapshotDidNotRecordFile
        );
    }
    assert_eq!(
        classify_unanalyzed_file(true, Failed, false),
        UnanalyzedFileCause::LatestAttemptFailed
    );
    // Negative control: an attempt that ended without a snapshot and
    // without a failure is neither reported as a failure nor in progress.
    for state in [Cancelled, Stopped, Succeeded] {
        assert_eq!(
            classify_unanalyzed_file(true, state, false),
            UnanalyzedFileCause::NoCommittedAnalysis
        );
    }
}

#[test]
fn every_cause_has_distinct_static_wording_without_unobserved_claims() {
    let causes = [
        UnanalyzedFileCause::NotOnDisk,
        UnanalyzedFileCause::AttemptInProgress,
        UnanalyzedFileCause::SnapshotDidNotRecordFile,
        UnanalyzedFileCause::LatestAttemptFailed,
        UnanalyzedFileCause::NoCommittedAnalysis,
    ];
    let texts: Vec<&str> = causes
        .iter()
        .map(|cause| unanalyzed_file_hover_route(*cause))
        .collect();
    for (index, text) in texts.iter().enumerate() {
        assert!(!text.contains("in this session"), "{text}");
        assert!(!text.contains("evidence appears"), "{text}");
        assert!(!text.contains("exposed"), "{text}");
        for other in &texts[index + 1..] {
            assert_ne!(text, other);
        }
    }
}
