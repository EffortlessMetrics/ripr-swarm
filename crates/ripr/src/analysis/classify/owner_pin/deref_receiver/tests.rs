#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::{
    DerefImpl, alias_names, attributes_are_std_derives, declares_tuple_struct, deref_body_target,
    file_deref_impls, first_param_is_shared_self, ident_run_start, impl_header_names,
    inside_item_macro, name_may_bind_outside_workspace, no_other_deref_may_reach,
    wrapper_spellings_inert, wrapper_value_unshadowed,
};
use std::collections::BTreeSet;

fn deref_impls(text: &str) -> Vec<DerefImpl> {
    file_deref_impls(text).unwrap_or_default()
}

#[test]
fn any_other_deref_that_may_reach_the_target_refuses() {
    let none = BTreeSet::new();
    let admitted = |text: &str, aliases: &BTreeSet<String>| {
        let impls = deref_impls(text);
        let position = impls
            .iter()
            .position(|item| item.wrapper == "Guard")
            .unwrap_or(usize::MAX);
        impls.get(position).and_then(|item| item.target.as_deref()) == Some("Inner")
            && no_other_deref_may_reach(&impls, position, "Inner", aliases)
    };
    let guard = "use std::ops::Deref; \
            impl Deref for Guard { type Target = Inner; fn deref(&self) -> &Inner { &self.0 } } ";
    assert!(admitted(guard, &none));
    assert!(admitted(
        &format!(
            "{guard} impl Deref for Mid {{ type Target = Other; fn deref(&self) -> &Other {{ &OTHER }} }}"
        ),
        &none
    ));
    for other in [
        // A deref that runs other code still hands the call an `Inner`.
        "impl Deref for Mid { type Target = Inner; fn deref(&self) -> &Inner { &OTHER } }",
        "impl Deref for Mid { type Target = Inner; fn deref(&self) -> &Inner { &self.0 } }",
        "impl Deref for Mid { type Target = crate::Inner; fn deref(&self) -> &crate::Inner { &self.0 } }",
        "impl Deref for Mid { #[allow(x)] fn deref(&self) -> &Self::Target { &self.0 } type Target = Inner; type Target = Inner; }",
        "impl Deref for Mid;",
    ] {
        assert!(!admitted(&format!("{guard} {other}"), &none), "{other}");
    }
    let alias = format!(
        "{guard} impl Deref for Mid {{ type Target = Alias; fn deref(&self) -> &Alias {{ &OTHER }} }}"
    );
    let aliases: BTreeSet<String> = alias_names("type Alias = Inner;").into_iter().collect();
    assert!(!admitted(&alias, &aliases));
    let renamed = format!(
        "{guard} impl Deref for Mid {{ type Target = Other; fn deref(&self) -> &Other {{ &OTHER }} }}"
    );
    let aliases: BTreeSet<String> = alias_names("use crate::Inner as Other;")
        .into_iter()
        .collect();
    assert!(!admitted(&renamed, &aliases));
    let target_alias = format!(
        "{guard} impl Deref for Mid {{ type Target = Target; fn deref(&self) -> &Target {{ &OTHER }} }}"
    );
    assert!(!admitted(&target_alias, &none));
    assert_eq!(
        alias_names("type Target = Inner; type r#A = B; let n = x as u32;"),
        ["A", "u32"]
    );
    assert!(impl_header_names(
        "impl Borrow<Inner> for Other { }",
        "Borrow"
    ));
    assert!(!impl_header_names(
        "fn f(x: &impl Display) { x.borrow() }",
        "Borrow"
    ));
    assert!(declares_tuple_struct(
        "pub struct Guard(pub Inner);",
        "Guard"
    ));
    assert!(!declares_tuple_struct(
        "struct Guard { inner: Inner }",
        "Guard"
    ));
    let call = "fn t() { assert_eq!(Guard(Inner { cap: 3 }).limit(), 7); }";
    assert!(wrapper_value_unshadowed(
        &format!("struct Guard(Inner); {call}"),
        "Guard",
        true
    ));
    assert!(wrapper_value_unshadowed(
        "struct Guard { inner: Inner } let g = Guard { inner };",
        "Guard",
        false
    ));
    for text in [
        "const Guard: fn(Inner) -> [u8; 7] = unrelated;",
        "pub static Guard: u8 = 0;",
        "fn t() { fn Guard(i: Inner) -> Other { todo() } }",
        "let mut Guard = |i| i;",
        "mod tests { use super::*; const r#Guard: fn(Inner) -> u8 = f; }",
    ] {
        assert!(!wrapper_value_unshadowed(text, "Guard", true), "{text}");
    }
    assert!(!wrapper_value_unshadowed(
        &format!("struct Guard {{ inner: Inner }} {call}"),
        "Guard",
        false
    ));
}

#[test]
fn a_name_a_non_workspace_import_or_the_prelude_may_bind_refuses() {
    let files =
        |texts: &[&str]| -> Vec<String> { texts.iter().map(|text| text.to_string()).collect() };
    let owner = "use std::ops::Deref; use super::*; pub struct Inner; extern \"C\" {}";
    assert!(!name_may_bind_outside_workspace(&files(&[owner]), "Inner"));
    for text in [
        "use other::Inner;",
        "pub use std::net; use crate::net::Inner;",
        "use crate::net::*;",
        "extern crate alloc;",
        "pub use other_crate::{Inner, Thing};",
        "use std::collections::*;",
    ] {
        assert!(
            name_may_bind_outside_workspace(&files(&[owner, text]), "Inner"),
            "{text}"
        );
    }
    assert!(name_may_bind_outside_workspace(
        &files(&["use std::string::String; struct Guard(String);"]),
        "String"
    ));
    for prelude in ["Vec", "Some", "None", "Ok", "Err"] {
        assert!(
            name_may_bind_outside_workspace(&files(&[owner]), prelude),
            "{prelude}"
        );
    }
}

#[test]
fn a_non_ascii_identifier_before_a_bang_is_scanned_by_character() {
    let source = "pub fn größe_ok(größe: u32) -> bool { größe!=0 }";
    assert!(!inside_item_macro(source, &[source.len() - 2]));
    assert_eq!(ident_run_start("let x = größe", &[]), "let x = ".len());
    assert_eq!(ident_run_start("é::größe", &[':']), 0);
    let foreign = "fn f() { äxt::make!(Guard) }";
    assert!(inside_item_macro(foreign, &[foreign.len() - 7]));
}

#[test]
fn only_a_field_projection_body_names_a_target() {
    for body in [
        " type Target = Inner; fn deref(&self) -> &Inner { &self.0 } ",
        " fn deref(&self) -> &Self::Target { &self.inner } type Target = Inner; ",
    ] {
        assert_eq!(deref_body_target(body).as_deref(), Some("Inner"), "{body}");
    }
    for body in [
        " type Target = Inner; fn deref(&self) -> &Inner { log(); &self.0 } ",
        " type Target = Inner; fn deref(&self) -> &Inner { &OTHER } ",
        " type Target = crate::Inner; fn deref(&self) -> &Inner { &self.0 } ",
        " type Target = Box<Inner>; fn deref(&self) -> &Box<Inner> { &self.0 } ",
        " type Target = Inner; fn deref(&self) -> &Inner { &self.0.inner } ",
    ] {
        assert_eq!(deref_body_target(body), None, "{body}");
    }
}

#[test]
fn deref_spellings_must_be_std_imports_or_headers() {
    let impls = |text: &str| file_deref_impls(text).map(|found| found.len());
    assert_eq!(
        impls("use std::ops::Deref; impl Deref for Guard { }"),
        Some(1)
    );
    assert_eq!(impls("impl std::ops::Deref for Guard { }"), Some(1));
    assert_eq!(impls("fn f() {}"), Some(0));
    for text in [
        "impl Deref for Guard { }",
        "use std::ops::Deref as D; impl D for Guard { }",
        "use crate::Deref; impl Deref for Guard { }",
        "trait Deref {} impl Deref for Guard { }",
        "use std::ops::Deref; impl<T> Deref for Guard<T> { }",
        "use std::ops::Deref; #[cfg(test)] impl Deref for Guard { }",
        "use std::ops::Deref; fn f<T: Deref>(t: T) {}",
        "use std::ops::*; impl Deref for Guard { }",
    ] {
        assert_eq!(impls(text), None, "{text}");
    }
}

#[test]
fn a_wrapper_spelling_outside_inert_positions_refuses() {
    for text in [
        "struct Guard(Inner); impl Guard { } fn t() { assert_eq!(Guard(x).limit(), 7); }",
        "impl std::ops::Deref for Guard { } let g: Guard = Guard(x);",
    ] {
        assert!(wrapper_spellings_inert(text, "Guard"), "{text}");
    }
    for text in [
        "impl Display for Guard { }",
        "impl Ext for &Guard { }",
        "type G = Guard;",
        "use crate::Guard as G;",
        "make_limit!(Guard);",
        "impl<T> Ext<Guard> for T { }",
    ] {
        assert!(!wrapper_spellings_inert(text, "Guard"), "{text}");
    }
    assert!(!inside_item_macro("assert!(Guard(x).ok())", &[8]));
}

#[test]
fn only_a_shared_self_receiver_and_std_derives_pass() {
    assert!(first_param_is_shared_self(
        "pub fn limit(&self) -> u32 { 1 }",
        "limit"
    ));
    assert!(first_param_is_shared_self(
        "fn limit( & self, n: u32) {}",
        "limit"
    ));
    for body in [
        "fn limit(&mut self) {}",
        "fn limit(self) {}",
        "fn limit(self: &Self) {}",
        "fn limit(&'a self) {}",
    ] {
        assert!(!first_param_is_shared_self(body, "limit"), "{body}");
    }
    assert!(attributes_are_std_derives(" #[derive(Debug, Clone)] pub "));
    assert!(attributes_are_std_derives(""));
    assert!(!attributes_are_std_derives(" #[derive(Debug, Limits)] "));
    assert!(!attributes_are_std_derives(" #[my_attr] "));
}
