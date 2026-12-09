#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

#[test]
fn only_complete_supports_a_full_denominator() {
    assert!(PythonRepoRunStatus::Complete.can_support_full_denominator());
}

#[test]
fn capped_partial_no_subject_and_disabled_never_support_a_full_denominator() {
    assert!(!PythonRepoRunStatus::Capped.can_support_full_denominator());
    assert!(
        !PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed: 2 },
        }
        .can_support_full_denominator()
    );
    assert!(!PythonRepoRunStatus::NoPythonSource.can_support_full_denominator());
    assert!(!PythonRepoRunStatus::Disabled.can_support_full_denominator());
}

#[test]
fn partial_reason_retains_the_failed_count() {
    let status = PythonRepoRunStatus::Partial {
        reason: PartialRunReason::ParseFailures { failed: 7 },
    };
    assert_eq!(
        status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed: 7 },
        }
    );
    assert_ne!(
        status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed: 8 },
        }
    );
}

#[test]
fn selected_is_the_discovery_stage_state() {
    // Discovery alone cannot claim a full denominator (#3666 review):
    // the evidence producer (PR B) must complete analysis first.
    assert!(!PythonRepoRunStatus::Selected.can_support_full_denominator());
    assert_eq!(PythonRepoRunStatus::Selected.as_str(), "selected");
}

#[test]
fn discovery_incomplete_reason_retains_the_unreadable_count() {
    let status = PythonRepoRunStatus::Partial {
        reason: PartialRunReason::DiscoveryIncomplete { unreadable: 3 },
    };
    assert!(!status.can_support_full_denominator());
    assert_ne!(
        status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::DiscoveryIncomplete { unreadable: 4 },
        }
    );
}

#[test]
fn unanalyzed_ambiguous_reason_retains_the_count_and_blocks_a_full_denominator() {
    let status = PythonRepoRunStatus::Partial {
        reason: PartialRunReason::UnanalyzedAmbiguous { count: 2 },
    };
    assert!(!status.can_support_full_denominator());
    assert_ne!(
        status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::UnanalyzedAmbiguous { count: 3 },
        }
    );
}

#[test]
fn status_labels_are_stable() {
    assert_eq!(PythonRepoRunStatus::Complete.as_str(), "complete");
    assert_eq!(PythonRepoRunStatus::Selected.as_str(), "selected");
    assert_eq!(
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed: 1 },
        }
        .as_str(),
        "partial"
    );
    assert_eq!(PythonRepoRunStatus::Capped.as_str(), "capped");
    assert_eq!(
        PythonRepoRunStatus::NoPythonSource.as_str(),
        "no_python_source"
    );
    assert_eq!(PythonRepoRunStatus::Disabled.as_str(), "disabled");
}
