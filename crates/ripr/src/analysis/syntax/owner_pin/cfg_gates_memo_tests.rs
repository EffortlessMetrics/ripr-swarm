#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

fn take_parses() -> usize {
    CFG_GATES_OF_FN_PARSES.with(|count| count.replace(0))
}

/// #13754: a run scope answers a repeated query from the memo, keyed by
/// the text, the name and the line, with the uncached answer.
#[test]
fn a_run_scope_answers_repeated_cfg_gate_queries_once() {
    let source = "#[cfg(feature = \"x\")]\nmod gated {\n    #[cfg(feature = \"y\")]\n    fn inner() {}\n}\nfn plain() {}\n";
    let queries = [("inner", 4), ("plain", 6), ("inner", 6)];
    let expected: Vec<_> = queries
        .iter()
        .map(|(name, line)| unestablished_cfg_gates_of_fn_uncached(source, name, *line))
        .collect();
    // Premises: a gated fn, an ungated fn and a miss each answer differently.
    assert_eq!(
        expected[0],
        Some(BTreeSet::from([
            "#[cfg(feature=\"x\")]".to_string(),
            "#[cfg(feature=\"y\")]".to_string(),
        ]))
    );
    assert_eq!(expected[1], Some(BTreeSet::new()));
    assert_eq!(expected[2], None);
    let _ = take_parses();
    for _ in 0..3 {
        for ((name, line), want) in queries.iter().zip(&expected) {
            assert_eq!(&unestablished_cfg_gates_of_fn(source, name, *line), want);
        }
    }
    assert_eq!(take_parses(), 9, "without a scope every query parses");
    let _scope = super::super::run_memo::enter();
    for _ in 0..3 {
        for ((name, line), want) in queries.iter().zip(&expected) {
            assert_eq!(&unestablished_cfg_gates_of_fn(source, name, *line), want);
        }
    }
    assert_eq!(
        take_parses(),
        3,
        "inside a scope each distinct query parses once"
    );
}
