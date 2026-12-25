#![cfg(not(ripr_lib_test_skip = "analysis::classify::removed_call"))]
use super::{call_paths, free_functions, reexports};

#[test]
fn only_free_calls_of_the_name_count() {
    let paths = |body: &str| call_paths(body, "tax");
    assert_eq!(
        paths("assert_eq!(tax(70), 10);"),
        vec![Vec::<String>::new()]
    );
    assert_eq!(paths("shop::tax (70)"), vec![vec!["shop".to_string()]]);
    for other in [
        "cart.tax(70)",
        "surtax(70)",
        "tax_of(70)",
        "let tax = 7;",
        "tax!(70)",
        "fn tax() {}",
        "// tax(70)",
        "let text = \"tax(70)\";",
    ] {
        assert!(paths(other).is_empty(), "{other}");
    }
}

#[test]
fn methods_and_nested_functions_are_not_free_functions() {
    let source = "pub fn tax(x: i32) -> i32 {\n    fn inner() {}\n    x / 7\n}\nmod m {\n    fn deep() {}\n}\nstruct S;\nimpl S {\n    fn method() {}\n}\n";
    let found: Vec<(String, usize, usize)> = free_functions(source)
        .into_iter()
        .map(|function| {
            (
                function.name,
                *function.lines.start(),
                *function.lines.end(),
            )
        })
        .collect();
    assert_eq!(
        found,
        vec![("tax".to_string(), 1, 4), ("deep".to_string(), 6, 6)]
    );
}

#[test]
fn a_reexport_or_another_definition_keeps_the_name_alive() {
    assert!(reexports("pub use other::tax;\n", "tax"));
    assert!(reexports(
        "macro_rules! m { () => { fn tax() {} } }\n",
        "tax"
    ));
    assert!(!reexports(
        "fn taxed() { assert_eq!(tax(70), 10); }\n",
        "tax"
    ));
    assert!(!reexports("use other::rate;\nlet x = tax(7);\n", "tax"));
}
