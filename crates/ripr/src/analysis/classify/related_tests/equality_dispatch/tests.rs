#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::*;

fn macros(body: &str) -> Vec<(bool, Vec<String>)> {
    comparison_macros(body)
        .into_iter()
        .map(|call| {
            (
                call.negated,
                call.operands.iter().map(|a| a.to_string()).collect(),
            )
        })
        .collect()
}

#[test]
fn comparison_macros_split_top_level_operands() {
    let found = macros("assert_eq!(a, f(b, c), \"msg {}\", x);");
    assert_eq!(found.len(), 1);
    assert!(!found[0].0);
    assert_eq!(&found[0].1[..2], ["a", "f(b, c)"]);
    let found = macros("assert_ne!(Key::new(1, 2), Key { id: 3, n: 4 });");
    assert_eq!(found.len(), 1);
    assert!(found[0].0);
    assert_eq!(found[0].1, ["Key::new(1, 2)", "Key { id: 3, n: 4 }"]);
}

#[test]
fn comparison_macros_ignore_other_macros_and_unbalanced_input() {
    assert!(macros("my_assert_eq!(a, b);").is_empty());
    assert!(macros("assert!(a == b);").is_empty());
    assert!(macros("assert_eq!(a, b").is_empty());
    assert_eq!(macros("debug_assert_ne!(a, b);").len(), 1);
    assert_eq!(macros("std::assert_eq!(a, b);").len(), 1);
    assert!(macros("other::assert_eq!(a, b);").is_empty());
    assert!(macros("foo_std::assert_eq!(a, b);").is_empty());
    assert!(macros("x::std::assert_eq!(a, b);").is_empty());
}

#[test]
fn operands_resolve_only_to_syntactically_established_types() {
    let before = "let a = Key::new(1);\nlet b: Key = make();\nlet c = make();\nlet d = Key::new(1).id();\nlet e = Key::other(1);\n";
    let ctor = |name: &str| (name == "new").then_some(true);
    for typed in [
        "a",
        "&a",
        "b",
        "Key::new(2)",
        "Key { id: 1 }",
        "Key(1)",
        "Key",
        "Key::Circle(1)",
    ] {
        assert!(operand_has_type(typed, "Key", before, &ctor), "{typed}");
    }
    for untyped in [
        "c",
        "d",
        "other",
        "make()",
        "Key::new(1).id()",
        "Key::make_other()",
        "Key::default()",
        "e",
        "a::Key { id: 1 }",
        "Other::new(1)",
        "String::from(\"x\")",
        "1",
        "Key::<u8>::new(1)",
        "",
    ] {
        assert!(
            !operand_has_type(untyped, "Key", before, &ctor),
            "{untyped}"
        );
    }
    // A declared associated function decides by its return type even
    // when its name is variant-cased; only an undeclared name may be a
    // variant constructor.
    let declared = |name: &str| (name == "Boiling").then_some(false);
    assert!(!operand_has_type("Key::Boiling()", "Key", "", &declared));
    assert!(operand_has_type("Key::Circle(1)", "Key", "", &declared));
}

#[test]
fn an_async_or_foreign_return_is_no_self_return() {
    assert!(signature_returns("    fn new() -> Self {", 1, "Key"));
    assert!(signature_returns(
        "    pub fn new(v: u8) -> Key {",
        1,
        "Key"
    ));
    assert!(!signature_returns("    async fn new() -> Self {", 1, "Key"));
    assert!(!signature_returns(
        "    pub async fn new() -> Key {",
        1,
        "Key"
    ));
    assert!(!signature_returns("    fn new() -> Other {", 1, "Key"));
    assert!(signature_returns("    fn asyncish() -> Self {", 1, "Key"));
}

#[test]
fn a_later_shadowing_let_decides_the_binding_type() {
    let before = "let a = Key::new(1);\nlet a = make();\n";
    assert!(!operand_has_type("a", "Key", before, &|_| Some(true)));
}

#[test]
fn user_macro_definitions_are_found_by_exact_name() {
    assert!(defines_macro(
        "macro_rules! assert_eq { () => {} }",
        "assert_eq"
    ));
    assert!(defines_macro("macro_rules!   assert_eq{}", "assert_eq"));
    assert!(!defines_macro(
        "macro_rules! assert_eq_all { () => {} }",
        "assert_eq"
    ));
    assert!(!defines_macro("fn assert_eq() {}", "assert_eq"));
}

fn eq_owner(id: &str) -> FunctionSummary {
    use crate::analysis::facts::FunctionSourceRole;
    FunctionSummary {
        id: crate::domain::SymbolId(id.to_string()),
        name: "eq".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

#[test]
fn an_impl_nested_in_another_impl_names_no_single_type() {
    let single = eq_owner("src/lib.rs::impl PartialEq for Key::eq");
    assert_eq!(partial_eq_impl_type(&single), Some("Key"));
    // Two `::impl ` segments: the id cannot say which impl owns `eq`.
    let nested = eq_owner("src/lib.rs::impl PartialEq for Outer::eq::impl PartialEq for Key::eq");
    assert_eq!(partial_eq_impl_type(&nested), None);
    let nested_other = eq_owner("src/lib.rs::impl Outer::run::impl PartialEq for Key::eq");
    assert_eq!(partial_eq_impl_type(&nested_other), None);
}

#[test]
fn plain_type_names_reject_paths_generics_and_references() {
    for plain in ["Key", "Key<'k>", "Key<'_>", "Key<'a, 'b>"] {
        assert_eq!(plain_type_name(plain), Some("Key"), "{plain}");
    }
    for other in [
        "",
        "key",
        "a::Key",
        "Key<T>",
        "Key<u8>",
        "Key<'a, T>",
        "Key<>",
        "&Key",
        "Key ",
        "Key<'a",
    ] {
        assert_eq!(plain_type_name(other), None, "{other:?}");
    }
}

#[test]
fn a_format_message_with_commas_never_changes_the_operands() {
    let masked = mask_comments_and_strings("assert_eq!(a, b, \"x,y,{}\", z);");
    let found = comparison_macros(&masked);
    assert_eq!(found.len(), 1);
    assert_eq!(&found[0].operands[..2], ["a", "b"]);
}

#[test]
fn imports_that_may_name_another_key_are_refused() {
    let file = std::path::Path::new("src/inner.rs");
    for refused in [
        "struct Key; use super::b::Key;",
        "struct Key; use crate::b::Key;",
        "struct Key; use other::Key;",
        "struct Key; use super::{Key, X};",
        "struct Key; use super::b::*;",
        "struct Key; use other::*;",
        "struct Key; use crate::Key;",
        "use super::Key;",
        "struct Key; mod m { struct Key; }",
        "struct Key; enum Key {}",
    ] {
        assert!(imports_other_type(refused, "Key", file), "{refused}");
    }
    for allowed in [
        "struct Key; use super::*;",
        "struct Key; use super::Key;",
        "struct Key; use std::collections::HashMap;",
        "struct Key; use super::other::Thing;",
        "struct KeyOther; struct Key;",
    ] {
        assert!(!imports_other_type(allowed, "Key", file), "{allowed}");
    }
    let root = std::path::Path::new("src/lib.rs");
    assert!(!imports_other_type(
        "struct Key; use crate::Key;",
        "Key",
        root
    ));
    assert!(imports_other_type("use crate::Key;", "Key", root));
}

#[test]
fn pattern_and_closure_rebindings_make_a_let_unreliable() {
    for rebound in [
        "let a = Key::new(1); for a in xs { ",
        "let a = Key::new(1); if let Some(a) = f() { ",
        "let a = Key::new(1); let (a, c) = f(); ",
        "let a = Key::new(1); xs.map(|a| a + 1); ",
        "let a = Key::new(1); let Wrap { a, .. } = w; ",
        "let a = Key::new(1); if let Foo { a } = x { ",
        "let a = Key::new(1); for S { a } in xs { ",
    ] {
        assert!(rebound_by_pattern(rebound, "a"), "{rebound}");
        assert!(
            !operand_has_type("a", "Key", rebound, &|_| Some(true)),
            "{rebound}"
        );
    }
    for plain in [
        "let a = Key::new(1); let b = Key::new(a); ",
        "let mut a = Key::new(1); f(a); ",
        "let a: Key = make(); for x in a.items() { ",
        "let a = Key::new(1); let b = Wrap { a }; ",
    ] {
        assert!(!rebound_by_pattern(plain, "a"), "{plain}");
    }
}

#[test]
fn match_arm_patterns_and_repeated_lets_are_ambiguous() {
    assert!(rebound_by_pattern(
        "match x { Some(a) => 1, None => 2 }; ",
        "a"
    ));
    assert!(!rebound_by_pattern("let a = K::new(); foo(a); ", "a"));
    assert_eq!(
        count_lets("let a = 1; { let mut a = 2; } let ab = 3;", "a"),
        2
    );
    assert_eq!(count_lets("let a = 1;", "a"), 1);
}

#[test]
fn a_value_item_of_the_type_name_shadows_its_constructor() {
    assert!(declares_value_named(
        "fn Key(v: i32) -> Other { Other(v) }",
        "Key"
    ));
    assert!(declares_value_named(
        "    const Key: Other = Other(1);",
        "Key"
    ));
    assert!(declares_value_named("static mut Key: u8 = 0;", "Key"));
    assert!(declares_value_named(
        "pub const fn Key() -> u8 { 0 }",
        "Key"
    ));
    assert!(declares_value_named("fn r#Key() {}", "Key"));
    // A `let` binding of the name shadows a braced struct's call
    // spelling: `Key(1)` then calls the local closure.
    assert!(declares_value_named("let Key = |x: i32| Other(x);", "Key"));
    assert!(declares_value_named("let mut Key = make;", "Key"));
    assert!(may_declare_value_named("let Key = make;", "Key"));
    assert!(!declares_value_named("letKey = 1;", "Key"));
    // A destructuring pattern binds nothing named `Key`, and `'static`
    // is a lifetime, not a `static` item.
    assert!(!declares_value_named("let Key(v) = k;", "Key"));
    assert!(!declares_value_named("if let Key(v) = k {}", "Key"));
    assert!(!declares_value_named("let Key { v } = k;", "Key"));
    assert!(!declares_value_named("if let Key::Fast = k {}", "Key"));
    assert!(!declares_value_named(
        "while let Key::Fast = next() {}",
        "Key"
    ));
    assert!(!declares_value_named("let Key::Only = k;", "Key"));
    assert!(!declares_value_named("if let Key::Circle(r) = k {}", "Key"));
    assert!(!declares_value_named(
        "let Key::A = k else { return };",
        "Key"
    ));
    assert!(!declares_value_named("while let Key :: A = k {}", "Key"));
    assert!(!declares_value_named("let r: &'static Key = &K;", "Key"));
    assert!(declares_value_named(
        "let Key: fn(i32) -> Other = mk;",
        "Key"
    ));
    // A type item, a call, a longer name or another keyword is no value
    // item of that name.
    assert!(!declares_value_named("pub struct Key(pub i32);", "Key"));
    assert!(!declares_value_named("let k = Key(1);", "Key"));
    assert!(!declares_value_named("fn KeyMaker() {}", "Key"));
    assert!(!declares_value_named("fn make() -> Key { Key(1) }", "Key"));
    assert!(!declares_value_named("let myfn Key = 1;", "Key"));
    // The raw prefilter keeps every masked hit, a comment between the
    // keyword and the name included, and drops a file with no candidate.
    assert!(may_declare_value_named("fn /* c */ Key() {}", "Key"));
    assert!(may_declare_value_named("fn // c\n    Key() {}", "Key"));
    assert!(may_declare_value_named("static mut Key: u8 = 0;", "Key"));
    assert!(!may_declare_value_named(
        "let k = Key(1);\nstruct Key;",
        "Key"
    ));
    assert!(!may_declare_value_named("fn make() {}", "Key"));
}

/// The production reading of one file's text: its pattern binders and
/// masked source, as `file_declares_value_named` hands them over.
fn pattern_binds(source: &str, name: &str) -> bool {
    let snapshot = crate::analysis::syntax::SourceSnapshot::new(source);
    binds_pattern_named(
        snapshot.pattern_binders(),
        &mask_comments_and_strings(source),
        name,
    )
}

#[test]
fn a_pattern_binder_of_the_type_name_shadows_its_call_spelling() {
    // #15801: every binder shape that is not `fn`/`const`/`static`/`let
    // Name` refuses, in parsed code.
    for body in [
        "let f = |Key: fn(i32) -> Other| { let x: T = Key(1).into(); };",
        "let f = |a: i32, Key| Key(a);",
        "for Key in makers { let x: T = Key(1).into(); }",
        "match maker { Key => { let x: T = Key(1).into(); } }",
        "match maker { Some(Key) => {} None => {} }",
        "if let Some(Key) = maker { let x: T = Key(1).into(); }",
        "while let Some(Key) = makers.pop() {}",
        "let (a, Key) = pair;",
        "let ref Key = maker;",
        "let [Key, ..] = makers;",
        "let Wrap { maker: Key } = wrap;",
        "let Wrap { Key } = wrap;",
        "let r#Key @ _ = maker;",
        "let Some(Key) = maker else { return; };",
    ] {
        let source = format!("struct Key {{ v: i32 }}\nfn t() {{\n    {body}\n}}\n");
        assert!(pattern_binds(&source, "Key"), "binder not read: {body}");
    }
    assert!(pattern_binds(
        "struct Key { v: i32 }\nfn t(Key: fn(i32) -> Other) { Key(1); }\n",
        "Key"
    ));
    // Uses of the type that bind nothing keep the reading.
    for body in [
        "let k = Key { v: 1 };",
        "let k: Key = make();",
        "let ks: Vec<(i32, Key)> = Vec::new();",
        "let f: fn(Key) -> Other = convert;",
        "let Key { v } = k;",
        "if let Key::Fast = k {}",
        "if let Some(Key { v }) = maybe {}",
        "let n = keyed(|k: Key| k.v);",
        "let x = make::<Key>();",
        "let key = Key::new(1);",
    ] {
        let source = format!("struct Key {{ v: i32 }}\nfn t() {{\n    {body}\n}}\n");
        assert!(!pattern_binds(&source, "Key"), "over-read: {body}");
    }
    // A comment or string naming a binder binds nothing.
    assert!(!pattern_binds(
        "struct Key { v: i32 }\nfn t() { let s = \"|Key| 1\"; /* for Key in x */ }\n",
        "Key"
    ));
}

#[test]
fn a_binder_inside_macro_arguments_is_read_from_the_text() {
    // Macro arguments are tokens to the parser, so the binder is found
    // by its position.
    for body in [
        "assert_eq!(apply(|Key: fn(i32) -> Other| Key(1)), 2);",
        "assert_eq!(apply(|a, Key| Key(a)), 2);",
        "assert!(matches!(maker, Some(Key) if Key(1) == 2));",
        "check!(for Key in makers { run(Key(1)); });",
        "check!(let (a, Key) = pair);",
        "check!(let ref Key = maker);",
        "check!(|mut Key| Key(1));",
        "check!(match m { [Key, ..] => 1, _ => 2 });",
        "check!(match m { Key @ _ => 1 });",
        "check!(|&Key| Key(1));",
        "check!(let Wrap { maker: Key } = wrap);",
        "check!(let Wrap { other, maker: Key, .. } = wrap);",
        "check!(let Wrap { Key } = wrap);",
        "check!(match m { Key => 1 });",
    ] {
        let source = format!("struct Key {{ v: i32 }}\nfn t() {{\n    {body}\n}}\n");
        assert!(
            pattern_binds(&source, "Key"),
            "macro binder not read: {body}"
        );
    }
    // Heads of a literal, call, path or generic, and a type after `:`,
    // `->`, `<` or `as`, are no binders.
    for body in [
        "assert_eq!(Key { v: 1 }.v, 1);",
        "assert_eq!(make(1, Key { v: 1 }), 1);",
        "assert_eq!(Key::new(1).v, 1);",
        "assert_eq!(apply(|k: Key| k.v), 1);",
        "assert_eq!(make::<Key>().v, 1);",
        "assert_eq!(size_of::<Map<u8, Key>>(), 8);",
        "assert_eq!((|| -> Key { make() })().v, 1);",
        "assert_eq!(apply(|a: Key, b: Key| a.v + b.v), 2);",
        "assert_eq!({ let k: Key = make(); k.v }, 1);",
    ] {
        let source = format!("struct Key {{ v: i32 }}\nfn t() {{\n    {body}\n}}\n");
        assert!(!pattern_binds(&source, "Key"), "over-read: {body}");
    }
    // An attribute's arguments are no macro arguments.
    assert!(!pattern_binds(
        "#[derive(Debug, Key)]\nstruct Key { v: i32 }\n",
        "Key"
    ));
    // A tuple or unit struct owns the value name, so its bare value in
    // a macro argument is the struct, not a binder.
    assert!(!pattern_binds(
        "struct Key;\nfn t() { assert_eq!(make(), Key); }\n",
        "Key"
    ));
    assert!(!pattern_binds(
        "struct Key(i32);\nfn t() { assert_eq!(wrap(1, Key), Key(1)); }\n",
        "Key"
    ));
    assert!(declares_value_struct("pub struct r#Key (i32);", "Key"));
    assert!(!declares_value_struct("struct Key { v: i32 }", "Key"));
    assert!(!declares_value_struct("struct KeyRing(i32);", "Key"));
    // A parsed identifier pattern still refuses beside such a struct.
    assert!(pattern_binds(
        "mod a { pub struct Key(i32); }\nfn t() { let f = |Key: fn(i32) -> i32| Key(1); }\n",
        "Key"
    ));
}

#[test]
fn a_file_without_a_clean_parse_is_read_from_the_text() {
    let broken = "struct Key { v: i32 }\nfn t() { let f = |Key: fn(i32) -> Other| Key(1); \n";
    let snapshot = crate::analysis::syntax::SourceSnapshot::new(broken);
    assert!(snapshot.pattern_binders().is_none());
    assert!(pattern_binds(broken, "Key"));
    assert!(!pattern_binds(
        "struct Key { v: i32 }\nfn t() { let k: Key = make(); \n",
        "Key"
    ));
}
