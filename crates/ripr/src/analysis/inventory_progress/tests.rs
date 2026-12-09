#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::inventory_progress"))]
use super::*;
use std::sync::Mutex;

#[test]
fn nested_listeners_restore_the_outer_reporter() {
    let outer = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));
    let inner = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));
    let outer_log = Arc::clone(&outer);
    let inner_log = Arc::clone(&inner);
    with_listener(
        Some(Arc::new(move |completed, total| match outer_log.lock() {
            Ok(mut log) => log.push((completed, total)),
            Err(poisoned) => poisoned.into_inner().push((completed, total)),
        })),
        || {
            report_units(1, 10);
            with_listener(
                Some(Arc::new(move |completed, total| match inner_log.lock() {
                    Ok(mut log) => log.push((completed, total)),
                    Err(poisoned) => poisoned.into_inner().push((completed, total)),
                })),
                || report_units(2, 10),
            );
            report_units(3, 10);
        },
    );
    report_units(4, 10);
    let outer_log = match outer.lock() {
        Ok(log) => log.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    let inner_log = match inner.lock() {
        Ok(log) => log.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    assert_eq!(
        outer_log,
        [(1, 10), (3, 10)],
        "inner install must not steal later outer reports"
    );
    assert_eq!(inner_log, [(2, 10)]);
}

#[test]
fn missing_listener_is_a_silent_no_op() {
    report_units(500, 10000);
}
