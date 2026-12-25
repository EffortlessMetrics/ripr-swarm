#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

fn take_parses() -> usize {
    CFG_GATES_OF_FN_PARSES.with(|count| count.replace(0))
}

/// #13754, #19968: a run scope answers every query of one text from a single
/// parse, with the answer an unscoped call gives.
#[test]
fn a_run_scope_answers_every_cfg_gate_query_of_a_text_from_one_parse() {
    let source = "#[cfg(feature = \"x\")]\nmod gated {\n    #[cfg(feature = \"y\")]\n    fn inner() {}\n}\nfn plain() {}\nmod a { fn twin() {} } mod b { fn twin() {} }\n#[cfg_attr(test, cfg(any()))]\nfn opaque() {}\n";
    let queries = [
        (
            ("inner", 4),
            Some(BTreeSet::from([
                "#[cfg(feature=\"x\")]".to_string(),
                "#[cfg(feature=\"y\")]".to_string(),
            ])),
        ),
        (("plain", 6), Some(BTreeSet::new())),
        // Wrong line, absent name, two functions on one line, opaque gate.
        (("inner", 6), None),
        (("absent", 6), None),
        (("twin", 7), None),
        (("opaque", 9), None),
    ];
    let _ = take_parses();
    for ((name, line), want) in &queries {
        assert_eq!(
            &unestablished_cfg_gates_of_fn(source, name, *line),
            want,
            "{name} at {line}"
        );
    }
    assert_eq!(
        take_parses(),
        queries.len(),
        "without a scope every query parses"
    );
    let _scope = super::super::run_memo::enter();
    for _ in 0..3 {
        for ((name, line), want) in &queries {
            assert_eq!(
                &unestablished_cfg_gates_of_fn(source, name, *line),
                want,
                "{name} at {line}"
            );
        }
    }
    assert_eq!(take_parses(), 1, "inside a scope the text parses once");
    assert_eq!(
        unestablished_cfg_gates_of_fn("fn plain( {", "plain", 1),
        None,
        "a text that does not parse cleanly names no function"
    );
}
