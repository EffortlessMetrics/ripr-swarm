#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;

#[test]
fn default_reads_the_working_tree_only_when_it_is_dirty() {
    assert_eq!(
        select_live_diff_source_with(DiffSourceRequest::Default, || true),
        LiveDiffSource::WorkingTree
    );
    assert_eq!(
        select_live_diff_source_with(DiffSourceRequest::Default, || false),
        LiveDiffSource::CommittedHistory
    );
}

#[test]
fn only_the_working_tree_source_reports_working_tree() {
    assert!(LiveDiffSource::WorkingTree.is_working_tree());
    assert!(!LiveDiffSource::CommittedHistory.is_working_tree());
}

#[test]
fn forced_sources_win_without_running_the_probe() {
    let ran = std::cell::Cell::new(false);
    let probe = || {
        ran.set(true);
        true
    };
    assert_eq!(
        select_live_diff_source_with(DiffSourceRequest::CommittedOnly, probe),
        LiveDiffSource::CommittedHistory
    );
    assert_eq!(
        select_live_diff_source_with(DiffSourceRequest::WorkingTree, || {
            ran.set(true);
            false
        }),
        LiveDiffSource::WorkingTree
    );
    assert!(
        !ran.get(),
        "a forced source must not spawn the dirtiness probe"
    );
}
