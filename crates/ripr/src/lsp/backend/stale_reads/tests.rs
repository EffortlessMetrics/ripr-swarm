#![cfg(not(ripr_lib_test_skip = "lsp"))]

use super::*;
use crate::lsp::state::AnalysisAttemptState;

fn marker(state: AnalysisAttemptState, snapshot: bool) -> LSPAny {
    let health = AnalysisHealth {
        state,
        snapshot_id: snapshot.then(|| "snapshot:1".to_string()),
        ..AnalysisHealth::default()
    };
    stale_read_marker_for(&health, false).unwrap_or(LSPAny::Null)
}

#[test]
fn marker_tells_a_wait_from_a_failure() {
    for (state, refresh_state) in [
        (AnalysisAttemptState::Queued, "in_flight"),
        (AnalysisAttemptState::Running, "in_flight"),
        (AnalysisAttemptState::Failed, "terminal"),
        (AnalysisAttemptState::Cancelled, "terminal"),
        (AnalysisAttemptState::Stopped, "stale_snapshot"),
    ] {
        let stale = marker(state, true);
        assert_eq!(stale["refresh_state"], refresh_state);
        // Only a wait says to ask again without running anything.
        assert_eq!(
            stale["recovery"]
                .as_str()
                .is_some_and(|text| !text.contains("ripr.refresh")),
            refresh_state == "in_flight",
            "{stale}"
        );
    }
}

#[test]
fn a_current_snapshot_and_a_missing_one_carry_no_marker() {
    assert_eq!(marker(AnalysisAttemptState::Succeeded, true), LSPAny::Null);
    assert_eq!(marker(AnalysisAttemptState::Stopped, false), LSPAny::Null);
}
