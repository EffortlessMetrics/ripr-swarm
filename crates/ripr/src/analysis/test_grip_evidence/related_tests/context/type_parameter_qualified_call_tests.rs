#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::test_grip_evidence"))]
use super::every_named_call_is_type_parameter_qualified as shadowed;

#[test]
fn a_type_parameter_qualifier_shadows_a_same_spelled_module() {
    let body = "fn route<helpers: Foreign>() -> Option<u32> {\n    helpers::read()\n}\n";
    assert!(shadowed(body, "route", "read"));
}

#[test]
fn a_module_qualifier_without_a_matching_parameter_keeps_the_call() {
    let body = "fn route<T: Foreign>() -> Option<u32> {\n    helpers::read()\n}\n";
    assert!(!shadowed(body, "route", "read"));
    let no_generics = "fn route() -> Option<u32> {\n    helpers::read()\n}\n";
    assert!(!shadowed(no_generics, "route", "read"));
}

#[test]
fn a_longer_function_name_sharing_the_prefix_is_not_the_declaration() {
    let longer = "fn route_more<helpers: Foreign>() {\n    helpers::read();\n}\n";
    assert!(!shadowed(longer, "route", "read"));
    let both = "fn route_more<T>() {}\nfn route<helpers: Foreign>() {\n    helpers::read();\n}\n";
    assert!(shadowed(both, "route", "read"));
}

#[test]
fn a_const_parameter_does_not_shadow_a_module() {
    let body = "fn route<const helpers: usize>() -> Option<u32> {\n    helpers::read()\n}\n";
    assert!(!shadowed(body, "route", "read"));
    let mixed = "fn route<const N: usize, helpers: Foreign>() {\n    helpers::read();\n}\n";
    assert!(shadowed(mixed, "route", "read"));
}

#[test]
fn a_turbofish_call_is_counted_and_keeps_the_function() {
    let mixed = "fn route<helpers: Foreign>() {\n    helpers::read();\n    crate::helpers::read::<u8>();\n}\n";
    assert!(!shadowed(mixed, "route", "read"));
    let qualified = "fn route<helpers: Foreign>() {\n    helpers::read::<u8>();\n}\n";
    assert!(shadowed(qualified, "route", "read"));
}

#[test]
fn one_unqualified_or_module_call_keeps_the_function() {
    let both = "fn route<helpers: Foreign>() {\n    helpers::read();\n    read();\n}\n";
    assert!(!shadowed(both, "route", "read"));
    let deeper = "fn route<helpers: Foreign>() {\n    crate::helpers::read();\n}\n";
    assert!(!shadowed(deeper, "route", "read"));
}
