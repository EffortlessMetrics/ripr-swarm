#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::*;

fn tokens(source: &str) -> Vec<String> {
    source.split_whitespace().map(str::to_string).collect()
}

fn may(source: &str, declared: &[&str]) -> bool {
    may_reach(source, declared, false)
}

fn may_reach(source: &str, declared: &[&str], head_reaches_macro: bool) -> bool {
    tokens_may_implement_for_std(
        &tokens(source),
        "Flags",
        "Vec",
        &|name| declared.contains(&name),
        &|| head_reaches_macro,
    )
}

#[test]
fn given_macro_declared_self_type_when_reading_impl_then_std_is_ruled_out() {
    assert!(!may(
        "struct TestFlags { } impl $ crate : : Flags for TestFlags { }",
        &[]
    ));
    assert!(!may("impl Flags for Indexed { }", &["Indexed"]));
    assert!(!may(
        "impl : : traits : : Flags for Wrapper < u8 > { }",
        &["Wrapper"]
    ));
}

#[test]
fn given_unestablished_self_type_when_reading_impl_then_credit_is_kept() {
    for source in [
        "impl Flags for Vec < u8 > { }",
        "impl $ crate : : Flags for $ name { }",
        "( $ name : ty ) = > { impl $ crate : : Flags for $ name { } }",
        "( $ name : ident ) = > { impl $ crate : : Flags for $ crate { } }",
        "( $ name : ident ) = > { impl Flags for $ other { } }",
        "( $ name : ident ) = > { impl Flags for $ name { } } ( $ name : tt ) = > { }",
        "impl Flags for Undeclared { }",
        "impl < T > Flags for T { }",
        "struct T { } impl Flags for T { }",
        "impl Flags for std : : vec : : Vec < u8 > { }",
        "impl Flags for & TestFlags { } struct TestFlags { }",
        "impl Flags for [ u8 ] { }",
        "impl Flags < u8 > for TestFlags { } struct TestFlags { }",
        "struct TestFlags { } impl Flags for TestFlags { } fn f < T : Flags > ( ) { }",
        "struct TestFlags { } impl Flags for TestFlags { } impl MyFlags for Vec < u8 > { }",
        "struct TestFlags { } impl $ other : : Flags for TestFlags { }",
        "struct TestFlags { } impl Flags for TestFlags ;",
        "struct TestFlags { } impl Flags for TestFlags { } \"Flags\"",
        "struct Unit { } impl Flags for Unit { } use Flags as MyFlags ;",
    ] {
        assert!(may(source, &[]), "{source}");
    }
}

#[test]
fn given_another_trait_impl_when_self_type_is_unestablished_then_credit_is_kept() {
    for source in [
        "struct Marker { } impl Flags for Marker { } impl CollectionOps for Vec < u8 > { }",
        "struct Marker { } impl Flags for Marker { } impl $ crate : : CollectionOps for $ name { }",
        "struct Marker { } impl Flags for Marker { } impl < T > CollectionOps for T { }",
        "struct Marker { } impl Flags for Marker { } impl < T > CollectionOps for Marker { }",
        "struct Marker { } impl Flags for Marker { } impl CollectionOps for other : : Marker { }",
        "struct Marker { } impl Flags for Marker { } impl CollectionOps for Undeclared { }",
        "struct Marker { } impl Flags for Marker { } impl CollectionOps for & Marker { }",
    ] {
        assert!(may(source, &[]), "{source}");
    }
}

#[test]
fn given_other_impls_for_established_types_when_reading_then_std_is_ruled_out() {
    for source in [
        "struct Marker { } impl Marker { } impl Flags for Marker { } impl Clone for Marker { }",
        "struct Marker { } impl Flags for Marker { } impl From < u8 > for Marker { }",
        "struct Marker { } impl Flags for Marker { } fn f ( ) - > impl Sized { for _ in 0 . . 1 { } }",
    ] {
        assert!(!may(source, &[]), "{source}");
    }
}

#[test]
fn given_ident_metavariable_self_type_when_head_reaches_no_macro_then_std_is_ruled_out() {
    for source in [
        "( $ name : ident ) = > { impl $ crate : : Flags for $ name { } }",
        "( $ P : ident ) = > { impl Flags for $ P { fn f ( ) { $ P : : g ( ) ; m ! { $ P : $ T } } } }",
        "( $ P : ident ) = > { impl < 'a > From < & 'a u8 > for $ P { } impl Flags for $ P { } }",
        "( $ P : ident ) = > { impl Flags for $ P { } fn f ( ) { < $ P as $ crate : : Flags > : : g ( ) ; } }",
        "( $ P : ident ) = > { impl Flags for $ P { } impl $ crate : : PublicFlags for $ P { } }",
        "( $ PublicBitFlags : ident ) = > { struct InternalBitFlags { } impl InternalBitFlags { } }",
    ] {
        assert!(!may(source, &[]), "{source}");
    }
}

#[test]
fn given_ident_metavariable_self_type_when_head_reaches_a_macro_then_credit_is_kept() {
    for source in [
        "( $ name : ident ) = > { impl $ crate : : Flags for $ name { } }",
        "( $ name : ident ) = > { impl Flags for $ name < u8 > { } }",
        "( $ P : ident ) = > { impl Clone for $ P { } }",
    ] {
        assert!(may_reach(source, &[], true), "{source}");
    }
}

#[test]
fn given_generics_beyond_lifetimes_when_reading_impl_then_credit_is_kept() {
    for source in [
        "( $ P : ident ) = > { impl < 'a , T > Clone for $ P { } }",
        "( $ P : ident ) = > { impl < const N : usize > Clone for $ P { } }",
        "( $ P : ident ) = > { impl < 'a > Flags for Vec < & 'a u8 > { } }",
        "struct M { } impl Flags for M { } fn f ( ) { < Vec < u8 > as Other > : : g ( ) ; } impl < T > Flags for T { }",
    ] {
        assert!(may(source, &[]), "{source}");
    }
}
