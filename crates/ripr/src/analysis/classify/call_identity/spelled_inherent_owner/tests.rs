#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]
use super::{
    cfg_attr_introduces_cfg, extern_crate_binds_segment, type_alias_in_module,
    type_alias_target_in_sources, type_head, type_path_tail,
};

#[test]
fn cfg_attr_gates_only_when_it_introduces_a_cfg() {
    assert!(!cfg_attr_introduces_cfg(
        "#![cfg_attr(docsrs, feature(doc_cfg))]"
    ));
    assert!(!cfg_attr_introduces_cfg("#[cfg_attr(not(test), no_std)]"));
    assert!(cfg_attr_introduces_cfg("#[cfg_attr(all(), cfg(any()))]"));
    // A `cfg` in the condition alone does not introduce one.
    assert!(!cfg_attr_introduces_cfg(
        "#[cfg_attr(cfg(windows), allow(dead_code))]"
    ));
}

#[test]
fn extern_crate_binds_only_a_rename() {
    assert!(extern_crate_binds_segment(
        "extern crate other as demo;\n",
        "demo"
    ));
    assert!(!extern_crate_binds_segment("extern crate demo;\n", "demo"));
    assert!(!extern_crate_binds_segment("extern crate other;\n", "demo"));
}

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
fn type_path_tail_strips_generic_arguments_like_the_owner_head() {
    assert_eq!(type_path_tail("crate::Real<u32>"), "Real");
    assert_eq!(type_path_tail("Foo<std::vec::Vec<u8>>"), "Foo");
    assert_eq!(
        type_alias_target_in_sources("pub type C = crate::Real<u32>;\n", "C").as_deref(),
        Some("Real")
    );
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
