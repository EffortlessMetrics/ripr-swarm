#![cfg(not(ripr_lib_test_skip = "analysis::workspace_prep_progress"))]

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[test]
fn listener_restores_after_work() {
    let calls = Arc::new(AtomicU64::new(0));
    let calls_for_listener = Arc::clone(&calls);
    let listener: UnitsListener = Arc::new(move |completed, total| {
        let _ = (completed, total);
        calls_for_listener.fetch_add(1, Ordering::Relaxed);
    });
    with_listener(Some(listener), || {
        report_indexed_files(2, 5);
    });
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    with_listener(None, || {
        report_indexed_files(1, 1);
    });
}
