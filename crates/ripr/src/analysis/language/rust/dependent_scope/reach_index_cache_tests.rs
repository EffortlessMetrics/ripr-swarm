#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::rust"))]
use super::most_recent_or_build;
use std::cell::Cell;

#[test]
fn alternating_keys_build_once_each_within_capacity() {
    let builds = Cell::new(0);
    let mut cache = Vec::new();
    for key in [1, 2, 1, 2, 1] {
        let value = most_recent_or_build(&mut cache, 2, key, |key| {
            builds.set(builds.get() + 1);
            Ok(*key * 10)
        });
        assert_eq!(value, Ok(&(key * 10)));
    }
    assert_eq!(builds.get(), 2, "A,B,A,B,A must not rebuild");
}

#[test]
fn a_third_key_evicts_the_stalest_entry() {
    let builds = Cell::new(0);
    let mut cache = Vec::new();
    for key in [1, 2, 1, 3, 2, 1] {
        let _ = most_recent_or_build(&mut cache, 2, key, |key| {
            builds.set(builds.get() + 1);
            Ok(*key)
        });
    }
    // 1,2 build; 1 hit; 3 evicts 2; 2 rebuilds (evicting 1); 1 rebuilds.
    assert_eq!(builds.get(), 5);
}

#[test]
fn a_failed_build_keeps_the_cache() {
    let mut cache = vec![(1, 10), (2, 20)];
    let failed = most_recent_or_build(&mut cache, 2, 3, |_| Err("boom".to_string()));
    assert_eq!(failed, Err("boom".to_string()));
    assert_eq!(cache, vec![(1, 10), (2, 20)]);
}
