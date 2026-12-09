#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::*;

#[test]
fn parses_map_collect_chain() {
    let chain = parse_iterator_chain("vec![1, 2].into_iter().map(inc).collect::<Vec<_>>()");
    assert!(chain.is_some(), "bounded map/collect chain");
    let Some(chain) = chain else {
        return;
    };
    assert_eq!(chain.inputs, vec!["1", "2"]);
    assert_eq!(chain.owner_path, "inc");
}

#[test]
fn fold_inc_body() {
    assert_eq!(
        fold_owner_body_at("fn inc(x: u32) -> u32 { x + 1 }", 1),
        Some(2)
    );
}
