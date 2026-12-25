#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

fn take_parses() -> usize {
    MODULE_GATE_PARSES.with(|count| count.replace(0))
}

/// #15290: a run scope answers a repeated module gate query from the memo
/// with the unmemoized answer, parsing once per distinct query.
#[test]
fn a_run_scope_answers_repeated_module_gate_queries_once() {
    let source = "mod a;\n#[cfg(test)]\nmod b;\n#[cfg(feature = \"x\")]\nmod c;\n#[cfg_attr(all(), cfg(feature = \"y\"))]\nmod h;\n#[cfg(any())]\nmod d;\nmod e;\nmod e;\n#[cfg(feature = \"x\")] mod f; mod g;\n";
    let queries = [
        (1, "mod a;"),
        (3, "mod b;"),
        (5, "mod c;"),
        (7, "mod h;"),
        (9, "mod d;"),
        (10, "mod e;"),
        (11, "mod e;"),
        (12, "mod f;"),
        (12, "mod g;"),
        (2, "mod a;"),
    ];
    let expected: Vec<_> = queries
        .iter()
        .map(|(line, declaration)| {
            module_declaration_unestablished_gate_uncached(source, *line, declaration)
        })
        .collect();
    // Premises: plain, cfg(test), unknown cfg, provably off, a missing
    // line, and a gated sibling next to a plain one on the same line.
    assert_eq!(
        expected,
        vec![
            Some(false),
            Some(false),
            Some(true),
            Some(true),
            None,
            Some(false),
            Some(false),
            Some(true),
            Some(false),
            None,
        ]
    );
    let _ = take_parses();
    for _ in 0..3 {
        for ((line, declaration), want) in queries.iter().zip(&expected) {
            assert_eq!(
                &module_declaration_unestablished_gate(source, *line, declaration),
                want
            );
        }
    }
    assert_eq!(take_parses(), 30, "without a scope every query parses");
    let _scope = super::super::run_memo::enter();
    let before = super::super::run_memo::memo_stats();
    for _ in 0..3 {
        for ((line, declaration), want) in queries.iter().zip(&expected) {
            assert_eq!(
                &module_declaration_unestablished_gate(source, *line, declaration),
                want
            );
        }
    }
    assert_eq!(
        take_parses(),
        10,
        "inside a scope each distinct query parses once"
    );
    let delta = super::super::run_memo::memo_stats().since(before);
    // Process-wide counters: parallel tests may add to the delta.
    assert!(
        delta.misses >= 10 && delta.hits >= 20,
        "memo delta {delta:?}"
    );
}
