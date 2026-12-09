#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::custom_eq"))]
use super::*;

#[test]
fn item_body_reads_braced_tuple_and_enum_definitions() {
    let source = "struct Line { sku: Sku, qty: u32 }\nstruct Pair(Sku, u8);\nenum Ev { A { s: Sku }, B }\nstruct Unit;\n";
    assert!(item_body(source, "Line").is_some_and(|body| body.contains("Sku")));
    assert!(item_body(source, "Pair").is_some_and(|body| body.contains("Sku")));
    assert!(item_body(source, "Ev").is_some_and(|body| body.contains("Sku")));
    assert_eq!(item_body(source, "Unit"), Some(""));
    assert_eq!(item_body(source, "Lin"), None);
    assert_eq!(item_body(source, "Missing"), None);
}

#[test]
fn item_body_skips_generic_bounds_and_where_clauses() {
    let generic = "struct Line<F: Fn() + PartialEq> { sku: Sku, callback: F }";
    assert!(item_body(generic, "Line").is_some_and(|body| body.contains("Sku")));
    let arrow = "struct Line<F: Fn() -> u8> { sku: Sku, callback: F }";
    assert!(item_body(arrow, "Line").is_some_and(|body| body.contains("Sku")));
    let bounded = "struct Line<F> where F: Fn() { sku: Sku, callback: F }";
    assert!(item_body(bounded, "Line").is_some_and(|body| body.contains("Sku")));
    let tuple = "struct Pair<T>(Sku, T);";
    assert!(item_body(tuple, "Pair").is_some_and(|body| body.contains("Sku")));
}

#[test]
fn item_body_keeps_to_whole_names() {
    assert_eq!(item_body("struct LineItem { a: Sku }", "Line"), None);
    assert_eq!(
        item_body("pub(crate) struct Line { a: u8 }", "Line"),
        Some(" a: u8 ")
    );
}

#[test]
fn element_type_names_separate_the_type_from_its_variant() {
    let names = |literal: &str| {
        element_type_names(literal).map(|element| (element.type_name, element.variant))
    };
    assert_eq!(names("Line"), Some(("Line".to_string(), None)));
    assert_eq!(names("model::Line"), Some(("Line".to_string(), None)));
    assert_eq!(
        names("Event::Shipped"),
        Some(("Event".to_string(), Some("Shipped".to_string())))
    );
    assert_eq!(
        names("foreign::Event::Shipped"),
        Some(("Event".to_string(), Some("Shipped".to_string())))
    );
    assert_eq!(names("Self"), None);
    assert_eq!(names("Self::Shipped"), None);
    assert!(names("lower::path").is_none());
}

fn index_with(source: &str) -> RustIndex {
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex::default());
    index.insert_file_only(
        std::path::PathBuf::from("src/lib.rs"),
        crate::analysis::facts::FileFacts {
            source: source.into(),
            ..Default::default()
        },
    );
    index
}

/// #10684: an embedded type no workspace file defines may carry an `eq`
/// the index cannot read; std types and workspace types do not.
#[test]
fn an_embedded_type_from_outside_the_workspace_may_compare_leniently() {
    let lenient = |source: &str| pushed_element_may_compare_leniently("Line", &index_with(source));
    // The control: every embedded type is a workspace type or std.
    assert!(!lenient(
        "pub struct Sku(pub String);\npub struct Line { sku: Sku, qty: u32 }\n"
    ));
    assert!(!lenient(
        "pub struct Line { sku: Option<String>, tags: Vec<String>, qty: u32 }\n"
    ));
    assert!(!lenient("pub struct Line<T> { sku: String, extra: T }\n"));
    assert!(!lenient(
        "pub struct Sku(String);\npub enum Kind { Plain, Tagged { sku: Sku } }\npub struct Line { kind: Kind }\n"
    ));
    // A type the workspace does not define, bare or qualified, nested in
    // std containers, or reached through a workspace type, is lenient.
    assert!(lenient(
        "use outside::Sku;\npub struct Line { sku: Sku, qty: u32 }\n"
    ));
    assert!(lenient("pub struct Line { sku: outside::Sku }\n"));
    assert!(lenient(
        "pub struct Line { skus: Vec<Option<outside::Sku>> }\n"
    ));
    assert!(lenient(
        "pub struct Inner { sku: outside::Sku }\npub struct Line { inner: Inner }\n"
    ));
    assert!(lenient(
        "pub enum Kind { Tagged { sku: outside::Sku } }\npub struct Line { kind: Kind }\n"
    ));
    // A variant that shares its name with its payload type still follows
    // the payload.
    assert!(lenient(
        "pub struct Circle { r: outside::R }\npub enum Shape { Circle(Circle) }\npub struct Line { shape: Shape }\n"
    ));
    assert!(!lenient(
        "pub struct Circle { r: u32 }\npub enum Shape { Circle(Circle) }\npub struct Line { shape: Shape }\n"
    ));
    // A trait object cannot derive `PartialEq`; it stays unresolved.
    assert!(lenient("pub struct Line { sku: Box<dyn Hashed> }\n"));
}

#[test]
fn generic_parameters_are_read_from_the_declaration() {
    assert_eq!(generic_parameters("<T, F: Fn() -> u8>"), ["T", "F"]);
    assert_eq!(
        generic_parameters("<'a, T: Clone + PartialEq, const N: usize>"),
        ["a", "T", "N"]
    );
    assert!(generic_parameters("").is_empty());
}

fn field_paths(source: &str, name: &str) -> Vec<String> {
    item_parts(source, name)
        .map(|item| field_type_paths(&item))
        .unwrap_or_default()
}

#[test]
fn field_type_paths_keep_qualified_paths_and_drop_non_types() {
    assert_eq!(
        field_paths(
            "struct L { a: outside::Sku, b: Vec<std::string::String>, c: u8 }",
            "L"
        ),
        ["outside::Sku", "Vec", "std::string::String"]
    );
    // Variant names, stacked attributes and discriminants are not types.
    assert_eq!(
        field_paths(
            "enum K { #[a] #[b(X)] A { s: Sku }, B = FIRST, C(Sku, u8) = 4, D }",
            "K"
        ),
        ["Sku", "Sku"]
    );
    // A variant that shares its payload's name still names the payload.
    assert_eq!(field_paths("enum S { Circle(Circle) }", "S"), ["Circle"]);
    // An array length is a constant, not a type.
    assert_eq!(
        field_paths("struct B { a: [u8; SIZE], b: [Sku; N] }", "B"),
        ["Sku"]
    );
}

/// #10684: the std allowlist applies to std paths, not to a familiar
/// basename a foreign type happens to share.
#[test]
fn a_foreign_type_named_like_a_std_type_may_compare_leniently() {
    let lenient = |source: &str| pushed_element_may_compare_leniently("Line", &index_with(source));
    assert!(!lenient("pub struct Line { sku: String }\n"));
    assert!(!lenient("pub struct Line { sku: std::string::String }\n"));
    assert!(lenient("pub struct Line { sku: outside::String }\n"));
    assert!(lenient("pub struct Line { sku: Vec<outside::String> }\n"));
    assert!(lenient("pub struct Line { sku: crate_x::Option<u8> }\n"));
    assert!(lenient(
        "use outside::String;\npub struct Line { sku: String }\n"
    ));
    assert!(lenient(
        "use outside::{Sku as String, Other};\npub struct Line { sku: String }\n"
    ));
    assert!(lenient(
        "use outside::*;\npub struct Line { sku: String }\n"
    ));
    // A braced group is read by its names, so a std path beside a foreign
    // one cannot hide the foreign `String`.
    assert!(lenient(
        "use {std::io, outside::String};\npub struct Line { sku: String }\n"
    ));
    assert!(lenient(
        "use {std::io, outside::String};\nuse std::collections::{HashMap, HashSet};\npub struct Line { sku: String }\n"
    ));
    assert!(!lenient(
        "use std::collections::{HashMap, HashSet};\nuse std::{fmt, path::PathBuf};\npub struct Line { sku: String, m: HashMap<u8, u8>, p: PathBuf }\n"
    ));
    assert!(lenient(
        "use std::{fmt::Display as String};\npub struct Line { sku: String }\n"
    ));
    assert!(!lenient(
        "use std::{io, collections::BTreeMap};\npub struct Line { sku: String }\n"
    ));
    // Workspace-relative globs and std imports keep the std reading.
    assert!(!lenient(
        "use super::*;\nuse std::collections::BTreeMap;\npub struct Line { sku: String, m: BTreeMap<u8, u8> }\n"
    ));
}

/// #10684: constants and attributes inside an enum do not read as
/// unknown field types.
#[test]
fn enum_discriminants_and_attributes_are_not_field_types() {
    let lenient = |source: &str| pushed_element_may_compare_leniently("Line", &index_with(source));
    assert!(!lenient(
        "pub enum Kind { A = FIRST, B = 2 }\npub struct Line { kind: Kind }\n"
    ));
    assert!(!lenient(
        "pub enum Kind { #[serde(skip)] #[doc(alias = ALIAS)] A, B }\npub struct Line { kind: Kind }\n"
    ));
    assert!(!lenient(
        "pub struct Line { buf: [u8; SIZE], name: String }\n"
    ));
    assert!(lenient(
        "pub enum Kind { #[a] #[b] A { s: outside::Sku } }\npub struct Line { kind: Kind }\n"
    ));
}
