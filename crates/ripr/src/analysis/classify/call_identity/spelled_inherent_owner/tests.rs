#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]
use super::{type_alias_in_module, type_alias_target_in_sources, type_head, type_path_tail};

#[test]
fn type_head_strips_rust_generics() {
    assert_eq!(type_head("Foo<T>"), "Foo");
    assert_eq!(type_head("Bar"), "Bar");
}

#[test]
fn type_path_tail_reads_the_last_segment() {
    assert_eq!(type_path_tail("crate::inner::Real"), "Real");
}

#[test]
fn type_alias_target_finds_a_matching_alias() {
    let source = "pub mod n {\n    pub type C = crate::Real;\n}\npub struct Real;\n";
    assert_eq!(
        type_alias_target_in_sources(source, "C").as_deref(),
        Some("Real")
    );
    assert_eq!(type_alias_target_in_sources(source, "Missing"), None);
}

#[test]
fn type_alias_in_module_respects_the_enclosing_mod() {
    let source = "pub mod n {\n    pub type C = crate::Real;\n}\npub mod other {\n    pub type C = crate::Shadow;\n}\n";
    assert_eq!(
        type_alias_in_module(source, "n", "C").as_deref(),
        Some("Real")
    );
    assert_eq!(
        type_alias_in_module(source, "other", "C").as_deref(),
        Some("Shadow")
    );
    assert_eq!(type_alias_in_module(source, "n", "D"), None);
}
