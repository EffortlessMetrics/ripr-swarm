#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "testing"))]
use super::{suffix_at, unique_temp_suffix};
use std::collections::BTreeSet;

fn from_parallel_threads(make: fn() -> String) -> Result<Vec<String>, String> {
    std::thread::scope(|scope| {
        let handles = (0..32).map(|_| scope.spawn(make)).collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_panic| "suffix thread panicked".to_owned())
            })
            .collect()
    })
}

fn require_distinct(suffixes: &[String]) -> Result<(), String> {
    let distinct = suffixes.iter().collect::<BTreeSet<_>>();
    if distinct.len() != suffixes.len() {
        return Err(format!("callers shared a suffix: {suffixes:?}"));
    }
    Ok(())
}

#[test]
fn parallel_callers_with_one_clock_reading_receive_distinct_suffixes() -> Result<(), String> {
    // A coarse clock hands concurrent callers the same stamp (#17292); the
    // sequence alone must keep their paths apart.
    let suffixes = from_parallel_threads(|| suffix_at(1_700_000_000_000_000_000))?;
    require_distinct(&suffixes)
}

#[test]
fn parallel_callers_receive_distinct_process_scoped_suffixes() -> Result<(), String> {
    let suffixes = from_parallel_threads(unique_temp_suffix)?;
    require_distinct(&suffixes)?;
    let process = format!("{}-", std::process::id());
    match suffixes.iter().find(|suffix| !suffix.starts_with(&process)) {
        Some(suffix) => Err(format!("suffix {suffix} does not name process {process}")),
        None => Ok(()),
    }
}
