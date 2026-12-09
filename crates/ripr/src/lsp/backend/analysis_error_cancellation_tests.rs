#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::analysis_error_was_cancellation;
use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken};

#[test]
fn refresh_error_is_a_cancellation_only_when_the_token_handed_the_abort_to_the_work() {
    // #4860: the backend's decision reads the attempt's token, never the
    // error text. A live token is a failure whatever the error says.
    let live = AnalysisCancellationToken::new();
    assert!(!analysis_error_was_cancellation(&live));

    // A recorded deadline that no checkpoint handed to the work is not the
    // attempt's outcome: the work failed on its own first.
    let unobserved = AnalysisCancellationToken::new();
    assert!(unobserved.cancel(AnalysisAbortKind::DeadlineExceeded));
    assert!(!analysis_error_was_cancellation(&unobserved));

    // Once a checkpoint hands the deadline to the work, the (possibly
    // wrapped) error is that abort for every kind.
    for kind in [
        AnalysisAbortKind::DeadlineExceeded,
        AnalysisAbortKind::Superseded,
        AnalysisAbortKind::Cancelled,
    ] {
        let token = AnalysisCancellationToken::new();
        assert!(token.cancel(kind));
        assert!(token.checkpoint().is_err());
        assert!(
            analysis_error_was_cancellation(&token),
            "{kind:?} observed at a checkpoint must classify as cancellation"
        );
    }
}
