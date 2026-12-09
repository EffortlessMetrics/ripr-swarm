#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::verus"))]
use super::*;

#[test]
fn exec_requires_ensures_produce_owner_bound_guard_fact() {
    let source = "use vstd::prelude::*;\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n    ensures r <= 200,\n{\n    x + 2\n}\n}\n";
    let facts = verus_guard_facts(source);
    assert_eq!(facts.len(), 1);
    let fact = &facts[0];
    assert_eq!(fact.owner_name, "inc");
    assert_eq!(fact.mode, VerusItemMode::Exec);
    assert_eq!(fact.requires.len(), 1);
    assert_eq!(fact.ensures.len(), 1);
    assert_eq!(fact.trust, VerusTrustBoundary::Checked);
    assert_eq!(fact.parser_version, PARSER_VERSION);
}

#[test]
fn spec_and_proof_modes_stay_distinct() {
    let source = "verus! {\nspec fn s(x: u32) -> bool\n    recommends x > 0,\n{ x > 1 }\nproof fn p(x: int) {\n    assert(x >= 0);\n}\n}\n";
    let facts = verus_guard_facts(source);
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0].mode, VerusItemMode::Spec);
    assert_eq!(facts[0].recommends.len(), 1);
    assert_eq!(facts[0].requires.len(), 0);
    assert_eq!(facts[1].mode, VerusItemMode::Proof);
}

#[test]
fn external_body_records_trust_without_implies_verified_body() {
    let source = "verus! {\n#[verifier(external_body)]\nfn trusted(x: u32) -> (r: u32)\n    ensures r == x,\n{\n    x\n}\n}\n";
    let facts = verus_guard_facts(source);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].trust, VerusTrustBoundary::ExternalBody);
}

#[test]
fn comment_and_string_verus_tokens_do_not_parse() {
    let source = "// verus! { fn f() {} }\nfn g() {}\n";
    assert!(verus_guard_facts(source).is_empty());
}

#[test]
fn guard_fact_at_line_resolves_header_clause() {
    let source = "verus! {\nfn f(x: u32) -> (r: u32)\n    ensures r == x,\n{ x }\n}\n";
    let facts = verus_guard_facts(source);
    assert!(guard_fact_at_line(&facts, 3).is_some_and(|f| f.owner_name == "f"));
}

#[test]
fn guard_fact_at_line_picks_second_item_in_multi_item_region() {
    let source = "verus! {\nfn a(x: u32) -> (r: u32)\n    ensures r == x,\n{ x }\nfn b(y: u32) -> (r: u32)\n    ensures r == y,\n{ y }\n}\n";
    let facts = verus_guard_facts(source);
    assert_eq!(facts.len(), 2);
    assert!(
        guard_fact_at_line(&facts, 6).is_some_and(|f| f.owner_name == "b"),
        "line 6 is b's ensures, not a's region tail"
    );
    assert!(guard_fact_at_line(&facts, 3).is_some_and(|f| f.owner_name == "a"),);
}

#[test]
fn header_start_line_is_fn_line_not_attribute_line() {
    let source = "verus! {\n#[verifier(external_body)]\nfn trusted(x: u32) -> (r: u32)\n    ensures r == x,\n{ x }\n}\n";
    let facts = verus_guard_facts(source);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].header_start_line, 3);
}

#[test]
fn same_name_outside_verus_region_is_not_admitted() {
    let source = "fn inc(x: u32) -> u32 { x }\nverus! {\nfn inc(x: u32) -> (r: u32)\n    ensures r == x,\n{ x }\n}\n";
    let facts = verus_guard_facts(source);
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].region_start_line, 2);
}
