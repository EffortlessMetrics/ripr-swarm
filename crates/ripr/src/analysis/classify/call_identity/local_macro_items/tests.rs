#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]
use super::local_macros_cannot_rebind_path_root;

const ITOA_TESTS: &str = r#"
macro_rules! test {
    ($($name:ident($value:expr, $expected:expr))*) => {
        $(
            #[test]
            fn $name() {
                let mut buffer = itoa::Buffer::new();
                let s = buffer.format($value);
                assert_eq!(s, $expected);
            }
        )*
    }
}

test! {
    test_u64_0(0u64, "0")
    test_u128_max(u128::MAX, "340282366920938463463374607431768211455")
}

#[test]
fn plain() {
    let mut buffer = itoa::Buffer::new();
    assert_eq!(buffer.format(0u8), "0");
}
"#;

fn cleared(source: &str) -> bool {
    local_macros_cannot_rebind_path_root(source, "itoa")
}

#[test]
fn a_macro_that_only_emits_test_functions_is_cleared() {
    assert!(cleared(ITOA_TESTS));
}

#[test]
fn a_definition_holding_a_binder_keyword_is_refused() {
    for binder in [
        "mod $name {}",
        "use other::$name;",
        "extern crate other as $name;",
        "struct $name;",
        "enum $name {}",
        "union $name { a: u8 }",
        "trait $name {}",
        "type $name = u8;",
    ] {
        let source =
            format!("macro_rules! emit {{ ($name:ident) => {{ {binder} }}; }}\nemit!(shadow);\n");
        assert!(!cleared(&source), "{source}");
    }
}

#[test]
fn a_call_handing_over_a_binder_keyword_or_the_name_is_refused() {
    let pass = "macro_rules! pass { ($($t:tt)*) => { $($t)* }; }\n";
    assert!(cleared(&format!("{pass}pass! {{ fn helper() {{}} }}\n")));
    assert!(!cleared(&format!("{pass}pass! {{ mod itoa {{}} }}\n")));
    assert!(!cleared(&format!(
        "{pass}pass! {{ use other as shadow; }}\n"
    )));
    assert!(!cleared(&format!("{pass}pass! {{ fn itoa() {{}} }}\n")));
    assert!(!cleared(&format!("{pass}pass! {{ fn r#itoa() {{}} }}\n")));
}

#[test]
fn a_macro_that_is_not_in_view_is_refused() {
    // Defined elsewhere, called in item position.
    assert!(!cleared("other_crate_macro! { anything }\n"));
    assert!(!cleared("paste::paste! { fn a() {} }\n"));
    // A definition that calls an unread macro, or one named by a metavariable.
    assert!(!cleared(
        "macro_rules! emit { ($name:ident) => { paste! { fn $name() {} } }; }\nemit!(a);\n"
    ));
    assert!(!cleared(
        "macro_rules! emit { ($m:ident) => { $m! { fn a() {} } }; }\nemit!(other);\n"
    ));
    assert!(!cleared(
        "macro_rules! emit { () => { other::make! { } }; }\nemit!();\n"
    ));
    // A nested definition could be called with anything later.
    assert!(!cleared(
        "macro_rules! emit { () => { macro_rules! inner { () => {}; } }; }\nemit!();\n"
    ));
    // Macros 2.0 and unparsable files are not read.
    assert!(!cleared("macro emit() {}\n"));
    assert!(!cleared(
        "macro_rules! emit { () => { fn a() {} }; }\nemit!(;\n"
    ));
}

#[test]
fn a_definition_after_its_call_or_defined_twice_is_refused() {
    assert!(!cleared(
        "emit!(a);\nmacro_rules! emit { ($name:ident) => { fn $name() {} }; }\n"
    ));
    assert!(!cleared(
        "macro_rules! emit { () => { fn a() {} }; }\nmacro_rules! emit { () => { fn b() {} }; }\nemit!();\n"
    ));
}

#[test]
fn a_local_macro_calling_another_local_macro_is_cleared() {
    assert!(cleared(
        "macro_rules! one { ($name:ident) => { fn $name() { assert!(true); } }; }\nmacro_rules! two { ($name:ident) => { one!($name); }; }\ntwo!(a);\n"
    ));
}
