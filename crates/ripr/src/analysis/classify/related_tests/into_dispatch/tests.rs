#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::{
    IntoSite, annotated_into_sites, binding_statement, declares_unit_struct, from_trait_source,
    may_leave_early, one_plain_top_level_impl, writes_fn_into,
};
use crate::analysis::extract::mask_comments_and_strings;

fn sites(body: &str) -> Vec<(String, String)> {
    let masked = mask_comments_and_strings(body);
    annotated_into_sites(&masked, "Fahrenheit")
        .into_iter()
        .map(|IntoSite { let_at, receiver }| {
            (
                masked.get(let_at..let_at + 3).unwrap_or("").to_string(),
                receiver.to_string(),
            )
        })
        .collect()
}

fn one(receiver: &str) -> Vec<(String, String)> {
    vec![("let".to_string(), receiver.to_string())]
}

#[test]
fn an_annotated_into_statement_is_a_site() {
    assert_eq!(
        sites("let f: Fahrenheit = Celsius(100).into();"),
        one("Celsius(100)")
    );
    assert_eq!(
        sites("let mut f : Fahrenheit = Celsius { deg: 100 } . into ( ) ;"),
        one("Celsius { deg: 100 }")
    );
    assert_eq!(
        sites("let c = Celsius(1);\nlet f: Fahrenheit = c.into();"),
        one("c")
    );
    assert_eq!(
        sites("let f: Fahrenheit = Celsius::new(1).into();"),
        one("Celsius::new(1)")
    );
}

#[test]
fn other_targets_and_spellings_are_not_sites() {
    assert!(sites("let f: Kelvin = Celsius(100).into();").is_empty());
    assert!(sites("let f = Celsius(100).into();").is_empty());
    assert!(sites("let f: Option<Fahrenheit> = Celsius(100).into();").is_empty());
    assert!(sites("show(Celsius(100).into());").is_empty());
    assert!(sites("let f: Fahrenheit = Celsius(100).into::<Fahrenheit>();").is_empty());
    assert!(sites("let f: Fahrenheit = Celsius(100).into().clone();").is_empty());
    assert!(sites("let f: Fahrenheit = Celsius(100).into_other();").is_empty());
    assert!(sites("let f: Fahrenheit = Celsius(100).into(x);").is_empty());
    assert!(sites("// let f: Fahrenheit = Celsius(100).into();").is_empty());
    assert!(sites("let s = \"let f: Fahrenheit = Celsius(1).into();\";").is_empty());
    assert!(sites("let (f, g): Fahrenheit = Celsius(100).into();").is_empty());
    assert!(sites("if a == Celsius(100).into();").is_empty());
}

#[test]
fn a_receiver_is_one_path_and_one_group() {
    // `a + Celsius(1)` ends at the group's path, so the `+` is between
    // the `=` and the receiver and no annotated `let` is found.
    assert!(sites("let f: Fahrenheit = a + Celsius(1).into();").is_empty());
    assert!(sites("let f: Fahrenheit = (&c).into();").is_empty());
    assert_eq!(sites("let f: Fahrenheit = &c.into();"), Vec::new());
}

#[test]
fn only_a_standard_from_of_a_plain_type_is_read() {
    assert_eq!(from_trait_source("From<Celsius>"), Some("Celsius"));
    assert_eq!(
        from_trait_source("std::convert::From<Celsius>"),
        Some("Celsius")
    );
    assert_eq!(
        from_trait_source("core::convert::From<Celsius>"),
        Some("Celsius")
    );
    assert_eq!(from_trait_source("From<&Celsius>"), None);
    assert_eq!(from_trait_source("From<Vec<u8>>"), None);
    assert_eq!(from_trait_source("From<u8>"), None);
    assert_eq!(from_trait_source("TryFrom<Celsius>"), None);
    assert_eq!(from_trait_source("local::From<Celsius>"), None);
}

#[test]
fn a_binding_has_one_let_and_a_unit_struct_is_declared_with_a_semicolon() {
    assert_eq!(
        binding_statement("let c = Celsius(1); ", "c"),
        Some("let c = Celsius(1)")
    );
    assert_eq!(
        binding_statement("let c = Celsius(1); let c = d; ", "c"),
        None
    );
    assert_eq!(binding_statement("let cc = Celsius(1); ", "c"), None);
    assert!(declares_unit_struct("pub struct Boiling;", "Boiling"));
    assert!(!declares_unit_struct("pub struct Boiling(u8);", "Boiling"));
    assert!(!declares_unit_struct("pub struct BoilingPoint;", "Boiling"));
}

#[test]
fn any_written_fn_into_is_found() {
    assert!(writes_fn_into(
        "impl Celsius { pub fn into(self) -> F { F(0) } }"
    ));
    assert!(writes_fn_into("trait MyInto { fn r#into(&self); }"));
    assert!(!writes_fn_into("fn into_inner(self) {}"));
    assert!(!writes_fn_into("let f: F = c.into();"));
}

#[test]
fn a_receiver_that_may_leave_the_test_early_is_refused() {
    assert!(!may_leave_early("Celsius(100)"));
    assert!(!may_leave_early("Celsius { deg: 100 }"));
    assert!(!may_leave_early("Celsius::new(1)"));
    assert!(may_leave_early(
        "Celsius(if early() { return } else { 100 })"
    ));
    assert!(may_leave_early("Celsius(read()?)"));
    assert!(may_leave_early("Celsius(panic!())"));
    assert!(may_leave_early("Celsius { deg: { 1 } }"));
    assert!(may_leave_early("Celsius(loop { break 1 })"));
}

#[test]
fn the_impl_and_its_types_must_be_plain_and_unconditional() {
    let plain = "pub struct C(pub i32);\npub struct F(pub i32);\nimpl From<C> for F {\n    fn from(c: C) -> Self {\n        F(c.0)\n    }\n}\n";
    assert!(one_plain_top_level_impl(plain, "C", "F"));
    let defaulted = plain.replace("pub struct C(pub i32);", "pub struct C<T = i32>(pub T);");
    assert!(!one_plain_top_level_impl(&defaulted, "C", "F"));
    let gated = plain.replace("impl From<C>", "#[cfg(not(test))]\nimpl From<C>");
    assert!(!one_plain_top_level_impl(&gated, "C", "F"));
    let gated_fn = plain.replace("    fn from", "    #[cfg(not(test))]\n    fn from");
    assert!(!one_plain_top_level_impl(&gated_fn, "C", "F"));
    let generic = plain.replace("impl From<C>", "impl<X> From<C>");
    assert!(!one_plain_top_level_impl(&generic, "C", "F"));
    let cfg_attr = plain.replace("impl From<C>", "#[cfg_attr(test, must_use)]\nimpl From<C>");
    assert!(!one_plain_top_level_impl(&cfg_attr, "C", "F"));
    // A non-cfg attribute leaves the impl plain.
    let allowed = plain.replace("impl From<C>", "#[must_use]\nimpl From<C>");
    assert!(one_plain_top_level_impl(&allowed, "C", "F"));
}
