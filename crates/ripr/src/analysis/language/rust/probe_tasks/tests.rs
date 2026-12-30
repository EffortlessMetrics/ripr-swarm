#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
use super::classify_each;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// The last item is taken by the other worker while the one before it
/// still runs, so no two items share a task. A block that held both would
/// run the last one only after the wait.
#[test]
fn an_idle_worker_takes_the_item_after_a_slow_one() -> Result<(), String> {
    const ITEMS: usize = 64;
    let items: Vec<usize> = (0..ITEMS).collect();
    let last_started = (Mutex::new(false), Condvar::new());
    let run = |item: &usize| {
        let (started, wake) = &last_started;
        if *item == ITEMS - 1
            && let Ok(mut started) = started.lock()
        {
            *started = true;
            wake.notify_all();
        }
        if *item != ITEMS - 2 {
            return (*item, true);
        }
        let started = started.lock().map_or(false, |started| {
            wake.wait_timeout_while(started, Duration::from_secs(20), |started| !*started)
                .is_ok_and(|(started, _)| *started)
        });
        (*item, started)
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .map_err(|error| error.to_string())?;
    let results = pool.install(|| classify_each(&items, run));
    let order: Vec<usize> = results.iter().map(|(item, _)| *item).collect();
    assert_eq!(order, items, "results keep the order of the items");
    assert!(
        results.iter().all(|(_, started)| *started),
        "the last item waited for the slow one before it"
    );
    Ok(())
}
