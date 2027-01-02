#![cfg(not(ripr_lib_test_skip = "analysis::classify::removed_call"))]
use super::{binds_or_passes, call_paths, free_functions, may_define_unseen, reexports};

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

#[test]
fn a_name_the_test_binds_itself_is_told_from_a_call() {
    for plain in [
        "fn t() { assert_eq!(tax(70), 10); }",
        "fn t() { use shop::tax; assert_eq!(tax (70), surtax); }",
    ] {
        assert!(!binds_or_passes(plain, "tax"), "{plain}");
    }
    for bound in [
        "let r = [f].map(|tax| tax(70));",
        "for tax in [f] { tax(70); }",
        "if let Some(tax) = f { tax(70); }",
        "match f { tax => tax(70) }",
        "const tax: fn(i32) -> i32 = f; tax(70);",
        "struct tax(i32); tax(70);",
        "mk!(tax); tax(70);",
        "fn tax(x: i32) -> i32 { x } tax(70);",
    ] {
        assert!(binds_or_passes(bound, "tax"), "{bound}");
    }
}

#[test]
fn an_included_file_or_an_item_macro_may_define_the_name() {
    for source in [
        "include!(\"gen.rs\");\n",
        "mk!(tax);\n",
        "mod m { mk! { u32, tax } }\n",
    ] {
        assert!(may_define_unseen(source, "tax"), "{source}");
    }
    for source in [
        "fn t() { assert_eq!(tax(70), 10); }\n",
        "mk!(taxes);\n",
        "mk!(\"tax\");\n",
        "// include!(tax)\n",
    ] {
        assert!(!may_define_unseen(source, "tax"), "{source}");
    }
}

/// A parse of these would overflow the stack.
#[test]
fn a_file_nested_too_deep_to_parse_defines_nothing_known() {
    let deep = |levels: usize| {
        format!(
            "// tax!\nfn tax() {{}}\npub fn d() {{{}{}}}\n",
            "{".repeat(levels),
            "}".repeat(levels)
        )
    };
    assert_eq!(free_functions(&deep(10)).len(), 2);
    assert!(!may_define_unseen(&deep(10), "tax"));
    assert!(free_functions(&deep(50_000)).is_empty());
    assert!(may_define_unseen(&deep(50_000), "tax"));
}

#[test]
fn a_local_in_an_ended_scope_does_not_hide_a_later_call() -> Result<(), String> {
    let test = crate::analysis::rust_index::summarize_file(
        "tests/t.rs".into(),
        "#[test]\nfn t() {\n for tax in [f] { tax(1); }\n assert_eq!(tax(70), 10);\n}\n"
            .to_string(),
    )
    .tests
    .into_iter()
    .next()
    .ok_or("no test")?;
    assert!(
        test.let_bindings
            .iter()
            .any(|binding| binding.name == "tax")
    );
    assert!(super::calls(&test, "tax"));
    Ok(())
}
