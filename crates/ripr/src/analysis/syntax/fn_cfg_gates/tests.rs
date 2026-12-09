#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;
use crate::analysis::syntax::nesting_parse_calls;

#[test]
fn memoized_gates_match_the_direct_reading_and_parse_once_per_run() {
    let source = "#[cfg(feature = \"x\")]\nfn gated() {}\n\nfn plain() {}\n";
    let direct_gated = owner_pin::unestablished_cfg_gates_of_fn(source, "gated", 2);
    let direct_plain = owner_pin::unestablished_cfg_gates_of_fn(source, "plain", 4);
    assert!(direct_gated.as_ref().is_some_and(|gates| !gates.is_empty()));
    assert_eq!(direct_plain, Some(BTreeSet::new()));
    let _scope = super::super::run_memo::enter();
    let before = nesting_parse_calls();
    for _ in 0..3 {
        assert_eq!(
            unestablished_cfg_gates_of_fn(source, "gated", 2),
            direct_gated
        );
        assert_eq!(
            unestablished_cfg_gates_of_fn(source, "plain", 4),
            direct_plain
        );
    }
    let parses = nesting_parse_calls() - before;
    assert_eq!(parses, 2, "one parse per distinct (name, line) in a run");
}
