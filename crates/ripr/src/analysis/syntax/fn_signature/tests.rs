#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

#[test]
fn free_function_signature_reads_params_and_return() -> Result<(), String> {
    let source = "pub fn price(amount: u32, threshold: u32) -> u32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n";
    let offset = source.find(">=").ok_or("fixture has a predicate")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(signature.name, "price");
    assert_eq!(signature.container, OwnerContainer::Free);
    assert_eq!(signature.receiver, None);
    assert_eq!(
        signature.params,
        vec![
            OwnerParam {
                name: Some("amount".to_string()),
                ty: "u32".to_string()
            },
            OwnerParam {
                name: Some("threshold".to_string()),
                ty: "u32".to_string()
            },
        ]
    );
    assert_eq!(signature.return_type.as_deref(), Some("u32"));
    assert!(signature.parent_modules.is_empty());
    Ok(())
}

#[test]
fn call_shape_renders_observed_params_and_return() -> Result<(), String> {
    let source = "pub fn greet(name: &str) -> String {\n    format!(\"HELLO, {}!\", name.to_uppercase())\n}\n";
    let offset = source.find("format!").ok_or("fixture has a body")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(
        signature.call_shape().as_deref(),
        Some("greet(name: &str) -> String")
    );
    Ok(())
}

#[test]
fn call_shape_includes_receiver_slot_for_methods() -> Result<(), String> {
    let source = "struct Bag;\nimpl Bag {\n    pub fn push(&mut self, value: i32) -> bool {\n        let _ = value;\n        true\n    }\n}\n";
    let offset = source.find("let _ =").ok_or("fixture has a body")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(
        signature.call_shape().as_deref(),
        Some("Bag::push(&mut self, value: i32) -> bool")
    );
    Ok(())
}

#[test]
fn call_shape_omits_arrow_for_unit_return() -> Result<(), String> {
    let source = "fn record(value: u8) {\n    let _ = value;\n}\n";
    let offset = source.find("let _ =").ok_or("fixture has a body")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(signature.call_shape().as_deref(), Some("record(value: u8)"));
    Ok(())
}

#[test]
fn call_shape_declines_unbound_type_generics() -> Result<(), String> {
    let source = "fn identity<T>(value: T) -> T {\n    value\n}\n";
    let offset = source.find("value\n").ok_or("fixture has a body")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(signature.call_shape(), None);
    Ok(())
}

#[test]
fn call_shape_declines_async_owners_instead_of_projecting_a_sync_shape() -> Result<(), String> {
    // #8259: `is_async` was parsed and then dropped. The sync-looking
    // projection `advance(input: u8) -> u8` is the residual this test
    // rejects; a direct call of an async owner yields a future, so
    // rustc rejects comparing that call to `u8` unless `.await` is
    // added (historical compiler control on #8191; not spawned here).
    let async_source = "pub async fn advance(input: u8) -> u8 {\n    input + 2\n}\n";
    let offset = async_source
        .find("input + 2")
        .ok_or("async fixture has a body")?;
    let signature = owner_signature_at(async_source, offset).ok_or("async signature parses")?;
    assert!(signature.is_async, "producer still records the async token");
    assert_eq!(signature.name, "advance");
    assert_eq!(signature.container, OwnerContainer::Free);
    assert_eq!(signature.call_shape(), None);
    // The same line lookup feeds explain/context; it must decline too.
    let at_line = owner_signature_at_line(async_source, 2).ok_or("line 2 is the body")?;
    assert!(at_line.is_async);
    assert_eq!(at_line.call_shape(), None);

    let sync_source = "pub fn advance(input: u8) -> u8 {\n    input + 2\n}\n";
    let offset = sync_source
        .find("input + 2")
        .ok_or("sync fixture has a body")?;
    let sync = owner_signature_at(sync_source, offset).ok_or("sync signature parses")?;
    assert!(!sync.is_async);
    assert_eq!(
        sync.call_shape().as_deref(),
        Some("advance(input: u8) -> u8")
    );

    let async_method = "struct Client;\nimpl Client {\n    pub async fn advance(&self, input: u8) -> u8 {\n        input + 2\n    }\n}\n";
    let offset = async_method
        .find("input + 2")
        .ok_or("method fixture has a body")?;
    let method = owner_signature_at(async_method, offset).ok_or("method signature parses")?;
    assert!(method.is_async);
    assert_eq!(
        method.container,
        OwnerContainer::Inherent {
            self_type: "Client".to_string()
        }
    );
    assert_eq!(method.call_shape(), None);
    Ok(())
}

#[test]
fn call_shape_declines_impl_generic_methods_even_without_own_generics() -> Result<(), String> {
    // The unbound generic belongs to the impl, not the method's own
    // parameter list: `has_type_generics` alone would miss it, so the
    // container fact must decline the shape too (review thread on #8191;
    // parity with `ripr agent stub`'s owner_generic_impl refusal).
    let source = "pub struct Bag<T>(T);\nimpl<T: Copy> Bag<T> {\n    pub fn get(&self, value: T, flag: bool) -> T {\n        if !flag { value } else { self.0 }\n    }\n}\n";
    let offset = source.find("if !flag").ok_or("fixture has a body")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(
        signature.container,
        OwnerContainer::GenericImpl("owner impl declares type or const generics")
    );
    assert_eq!(signature.call_shape(), None);
    Ok(())
}

#[test]
fn owner_signature_at_line_finds_the_innermost_covering_function() -> Result<(), String> {
    let source = "pub fn outer() -> u8 {\n    fn inner(flag: bool) -> u8 {\n        if flag { 1 } else { 2 }\n    }\n    inner(true)\n}\n";
    let signature = owner_signature_at_line(source, 3).ok_or("line 3 sits inside `inner`")?;
    assert_eq!(signature.name, "inner");
    // A nested `fn` cannot be named and called from a test surface, so
    // the call shape declines even though the signature resolves.
    assert_eq!(signature.call_shape(), None);
    let outer = owner_signature_at_line(source, 5).ok_or("line 5 sits inside `outer`")?;
    assert_eq!(outer.name, "outer");
    assert_eq!(outer.call_shape().as_deref(), Some("outer() -> u8"));
    Ok(())
}

#[test]
fn owner_signature_at_line_declines_outside_any_function() {
    let source = "const ANSWER: u8 = 42;\n";
    assert_eq!(owner_signature_at_line(source, 1), None);
}

#[test]
fn owner_signature_at_line_declines_sibling_functions_sharing_a_line() {
    // A line-only lookup cannot tell which sibling owns the changed
    // expression, so the shape declines instead of naming the wrong one.
    let source = "fn first() -> u8 { 1 } fn second() -> u8 { 2 }\n";
    assert_eq!(owner_signature_at_line(source, 1), None);
}

#[test]
fn method_signature_reads_receiver_and_inherent_self_type() -> Result<(), String> {
    let source = "mod units {\n    pub struct ByteSize(u64);\n    impl ByteSize {\n        pub fn as_whole_units(&self, unit: u64) -> u64 {\n            if unit == 0 { 0 } else { self.0 / unit }\n        }\n    }\n}\n";
    let offset = source.find("unit == 0").ok_or("fixture has a predicate")?;
    let signature = owner_signature_at(source, offset).ok_or("signature parses")?;
    assert_eq!(signature.name, "as_whole_units");
    assert_eq!(
        signature.container,
        OwnerContainer::Inherent {
            self_type: "ByteSize".to_string()
        }
    );
    assert_eq!(signature.receiver, Some(OwnerReceiver::Ref));
    assert_eq!(signature.parent_modules, vec!["units".to_string()]);
    Ok(())
}

#[test]
fn trait_default_and_generic_owners_are_unsupported() -> Result<(), String> {
    let trait_source = "trait T {\n    fn f(&self, x: u8) -> u8 { if x > 3 { 1 } else { 0 } }\n}\n";
    let offset = trait_source.find("x > 3").ok_or("predicate")?;
    let signature = owner_signature_at(trait_source, offset).ok_or("parses")?;
    assert!(matches!(
        signature.container,
        OwnerContainer::Unsupported(_)
    ));

    let generic_source =
        "fn g<T: Into<u8>>(x: T) -> u8 { let v = x.into(); if v > 3 { 1 } else { 0 } }\n";
    let offset = generic_source.find("v > 3").ok_or("predicate")?;
    let signature = owner_signature_at(generic_source, offset).ok_or("parses")?;
    assert!(signature.has_type_generics);
    Ok(())
}

#[test]
fn lifetime_only_impls_are_plain_and_type_generic_impls_are_generic() -> Result<(), String> {
    let container = |source: &str| -> Result<OwnerContainer, String> {
        let offset = source.find("n > 1").ok_or("predicate")?;
        Ok(owner_signature_at(source, offset)
            .ok_or("parses")?
            .container)
    };
    let method = "fn f(&mut self, n: u8) -> u8 { if n > 1 { 1 } else { 0 } }";
    assert_eq!(
        container(&format!("impl<'a> Parser<'a> {{ {method} }}"))?,
        OwnerContainer::Inherent {
            self_type: "Parser<'a>".to_string()
        }
    );
    assert_eq!(
        container(&format!("impl Parser<'_> {{ {method} }}"))?,
        OwnerContainer::Inherent {
            self_type: "Parser<'_>".to_string()
        }
    );
    assert_eq!(
        container(&format!(
            "impl<'a> std::fmt::Display for P<'a> {{ {method} }}"
        ))?,
        OwnerContainer::TraitImpl {
            self_type: "P<'a>".to_string(),
            trait_path: Some("std::fmt::Display".to_string()),
        }
    );
    for generic in ["impl<T> W<T>", "impl W<u8>", "impl<const N: usize> A<N>"] {
        assert!(
            matches!(
                container(&format!("{generic} {{ {method} }}"))?,
                OwnerContainer::GenericImpl(_)
            ),
            "{generic}"
        );
    }
    Ok(())
}

#[test]
fn field_init_is_returned_only_for_the_returned_literal() {
    let at = |source: &str, needle: &str| {
        source
            .find(needle)
            .and_then(|offset| field_init_is_returned(source, offset))
    };
    let tail = "fn f(n: u8) -> S { S { a: n + 1, b: 0 } }";
    assert_eq!(at(tail, "a: n + 1"), Some(true));
    let returned = "fn f(n: u8) -> S { if n > 9 { return (S { a: n, b: 1 }); } S { a: 0, b: 0 } }";
    assert_eq!(at(returned, "a: n, b: 1"), Some(true));
    let nested_block = "fn f(n: u8) -> S { unsafe { S { a: n, b: 2 } } }";
    assert_eq!(at(nested_block, "a: n, b: 2"), Some(true));
    let bound = "fn f(n: u8) -> u8 { let s = S { a: n, b: 3 }; s.a }";
    assert_eq!(at(bound, "a: n, b: 3"), Some(false));
    let wrapped = "fn f(n: u8) -> Option<S> { Some(S { a: n, b: 4 }) }";
    assert_eq!(at(wrapped, "a: n, b: 4"), Some(false));
    let inner = "fn f(n: u8) -> O { O { s: S { a: n, b: 5 } } }";
    assert_eq!(at(inner, "a: n, b: 5"), Some(false));
    let closure = "fn f(n: u8) -> u8 { let g = || { return S { a: n, b: 6 }; }; 0 }";
    assert_eq!(at(closure, "a: n, b: 6"), Some(false));
    let async_block = "fn f(n: u8) -> u8 { let g = async { return S { a: n, b: 8 }; }; 0 }";
    assert_eq!(at(async_block, "a: n, b: 8"), Some(false));
    let branch = "fn f(n: u8) -> S { if n > 1 { S { a: n, b: 7 } } else { S { a: 0, b: 0 } } }";
    assert_eq!(at(branch, "a: n, b: 7"), Some(false));
    assert_eq!(at(tail, "fn f"), None);
}

#[test]
fn owner_fn_line_span_finds_the_innermost_function() {
    let source = "fn a() {\n    1;\n}\n\nfn b(x: u8) -> u8 {\n    if x > 1 { 2 } else { 3 }\n}\n";
    assert_eq!(owner_fn_line_span(source, 6), Some((5, 7)));
    assert_eq!(owner_fn_line_span(source, 2), Some((1, 3)));
    assert_eq!(owner_fn_line_span(source, 4), None);
}

/// The span lookup answers as the per-function newline count did, on the
/// first and last line, past the end, at line 0, for nested and
/// same-line functions, and across a CRLF file (#15621).
#[test]
fn line_lookups_match_counting_newlines_before_each_function() {
    let counted_span = |source: &str, line: usize| {
        let parse = parse_clean_source_file(source)?;
        let line_of = |at: TextSize| {
            source
                .get(..usize::from(at))
                .map_or(1, |prefix| prefix.matches('\n').count() + 1)
        };
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                let range = function.syntax().text_range();
                line_of(range.start()) <= line && line <= line_of(range.end())
            })
            .max_by_key(|function| function.syntax().text_range().start())
            .map(|function| {
                let range = function.syntax().text_range();
                (line_of(range.start()), line_of(range.end()))
            })
    };
    let sources = [
        "fn a() {\n    1;\n}\n\nfn b(x: u8) -> u8 {\n    if x > 1 { 2 } else { 3 }\n}\n",
        "fn outer() {\n    fn inner() -> u8 {\n        7\n    }\n    inner();\n}",
        "fn a() {} fn b() {}\nfn c() -> u8 { 1 }\n",
        "fn a() -> u8 {\r\n    1\r\n}\r\nfn b() {}\r\n",
        "\n\n   fn late() {\n}\n\n",
        "",
    ];
    for source in sources {
        let lines = source.matches('\n').count() + 3;
        for line in 0..lines {
            assert_eq!(
                owner_fn_line_span(source, line),
                counted_span(source, line),
                "line {line} of {source:?}"
            );
        }
    }
}

/// Each lookup reads the file's newlines once. Counting them again for
/// every function made one lookup quadratic in a file of many functions,
/// and `ripr check` asks once per finding: 1,900 new functions appended
/// to an 8,000-function file took 80 s in a release build (#15621).
#[test]
fn a_line_lookup_in_a_file_of_many_functions_reads_its_newlines_once() {
    const FUNCTIONS: usize = 18_000;
    let source = (0..FUNCTIONS)
        .map(|n| {
            format!("pub fn f{n}(x: u64) -> u64 {{ if x > {n} {{ x + {n} }} else {{ x }} }}\n")
        })
        .collect::<String>();
    let started = std::time::Instant::now();
    for line in [1, FUNCTIONS / 2, FUNCTIONS - 1, FUNCTIONS] {
        assert_eq!(owner_fn_line_span(&source, line), Some((line, line)));
        assert_eq!(
            owner_signature_at_line(&source, line).map(|signature| signature.name),
            Some(format!("f{}", line - 1))
        );
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(30),
        "8 lookups in {FUNCTIONS} functions took {elapsed:?}"
    );
}

#[test]
fn call_argument_facts_classifies_call_built_arguments_from_the_tree() {
    let built = |contents: &str| {
        call_argument_facts(contents).map(|facts| {
            facts
                .into_iter()
                .map(|fact| (fact.text, fact.built_by_call))
                .collect::<Vec<_>>()
        })
    };
    // Free, path, turbofish (with a comma inside its generics), method,
    // wrapped and field-of-call arguments are built by a call.
    assert_eq!(
        built("big_order(), fixtures::order(), build::<Order, u8>(), order.amount()"),
        Some(vec![
            ("big_order()".to_string(), true),
            ("fixtures::order()".to_string(), true),
            ("build::<Order, u8>()".to_string(), true),
            ("order.amount()".to_string(), true),
        ])
    );
    assert_eq!(
        built("&big(), (big()), parse(s)?, big_order().amount"),
        Some(vec![
            ("&big()".to_string(), true),
            ("(big())".to_string(), true),
            ("parse(s)?".to_string(), true),
            ("big_order().amount".to_string(), true),
        ])
    );
    // Literals, identifiers, macros, operators over a call, closures,
    // blocks, and call-shaped text inside a string are not.
    assert_eq!(
        built(r#"5000, amount, amount!(), base() + 1, || big(), { big() }, "big()""#),
        Some(vec![
            ("5000".to_string(), false),
            ("amount".to_string(), false),
            ("amount!()".to_string(), false),
            ("base() + 1".to_string(), false),
            ("|| big()".to_string(), false),
            ("{ big() }".to_string(), false),
            (r#""big()""#.to_string(), false),
        ])
    );
    // Text that is not exactly one argument list fails closed.
    assert_eq!(built("a); evil("), None);
    assert_eq!(built("big("), None);
}

#[test]
fn single_comparison_accepts_one_operator_and_refuses_compounds() {
    assert_eq!(
        single_comparison("amount >= threshold"),
        Some(ComparisonFact {
            lhs: "amount".to_string(),
            op: ">=".to_string(),
            rhs: "threshold".to_string(),
        })
    );
    assert_eq!(
        single_comparison("if x < 10").map(|fact| fact.rhs),
        Some("10".to_string())
    );
    assert_eq!(single_comparison("a > 1 && b < 2"), None);
    assert_eq!(single_comparison("is_ready(x)"), None);
}

#[test]
fn logical_chain_op_reads_the_outermost_connective_of_a_chain() {
    for (condition, op) in [
        ("a || b || c", Some("||")),
        ("if a && b && c", Some("&&")),
        ("(a || b && c)", Some("||")),
        ("a && (b || c)", None),
        ("a || b", None),
        ("a >= b", None),
        ("let Some(x) = y && a && b", None),
        ("a && b && let Some(x) = y", None),
    ] {
        assert_eq!(logical_chain_op(condition), op, "{condition}");
    }
}

#[test]
fn single_logical_accepts_one_connective_and_refuses_chains() {
    assert_eq!(
        single_logical("in_stock && paid").map(|fact| (fact.lhs, fact.op, fact.rhs)),
        Some(("in_stock".to_string(), "&&".to_string(), "paid".to_string()))
    );
    assert_eq!(
        single_logical("if x > 0 || (a && b)").map(|fact| (fact.op, fact.rhs)),
        Some(("||".to_string(), "(a && b)".to_string()))
    );
    assert_eq!(single_logical("a && b && c"), None);
    assert_eq!(single_logical("a || b && c"), None);
    assert_eq!(single_logical("a >= b"), None);
    assert_eq!(single_logical("if let Some(x) = y && z"), None);
    assert_eq!(
        single_logical("if (in_stock || paid)").map(|fact| (fact.lhs, fact.op, fact.rhs)),
        Some(("in_stock".to_string(), "||".to_string(), "paid".to_string()))
    );
    assert_eq!(
        single_logical("!a || x > 0").map(|fact| (fact.lhs, fact.rhs)),
        Some(("!a".to_string(), "x > 0".to_string()))
    );
}

#[test]
fn local_type_traits_count_partial_eq_only_against_the_type_itself() {
    let source = "#[derive(Debug, Clone)]
pub struct Seen(u8);
impl PartialEq<u8> for Seen {
    fn eq(&self, other: &u8) -> bool { self.0 == *other }
}
#[derive(Debug)]
pub struct Own(u8);
impl std::cmp::PartialEq<Self> for Own {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
";
    let seen = local_type_traits(source, "Seen").unwrap_or_default();
    assert!(seen.iter().any(|t| t == "Debug"), "{seen:?}");
    assert!(seen.iter().any(|t| t == "PartialEq<u8>"), "{seen:?}");
    assert!(!seen.iter().any(|t| t == "PartialEq"), "{seen:?}");
    let own = local_type_traits(source, "Own").unwrap_or_default();
    assert!(own.iter().any(|t| t == "PartialEq"), "{own:?}");
    assert_eq!(local_type_traits(source, "Missing"), None);
    let gated = "#[derive(Debug)]
pub struct Out(u8);
#[cfg(feature = \"cmp\")]
impl PartialEq for Out {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
";
    let out = local_type_traits(gated, "Out").unwrap_or_default();
    assert!(!out.iter().any(|t| t == "PartialEq"), "{out:?}");
    let inner_gated = "#[derive(Debug)]
pub struct Out(u8);
mod cmp {
    #![cfg(feature = \"cmp\")]
    use super::Out;
    impl PartialEq for Out {
        fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
    }
}
";
    let out = local_type_traits(inner_gated, "Out").unwrap_or_default();
    assert!(!out.iter().any(|t| t == "PartialEq"), "{out:?}");
}

#[test]
fn imports_with_std_names_shadow_them() {
    let shadows = |source: &str, name: &str| shadows_type_name(source, name);
    assert!(shadows("use crate::time::Duration;", "Duration"));
    assert!(shadows("use crate::time::{Instant, Duration};", "Duration"));
    assert!(shadows("use crate::Opaque as String;", "String"));
    assert!(shadows("use crate::prelude::*;", "String"));
    assert!(shadows("pub struct Duration(u64);", "Duration"));
    assert!(shadows("use std::sync::Mutex as Vec;", "Vec"));
    assert!(!shadows("use std::time::Duration;", "Duration"));
    assert!(!shadows("use std::collections::*;", "HashMap"));
    assert!(!shadows("use core::{cmp::Ordering, fmt};", "Ordering"));
    assert!(shadows("use super::*;", "String"));
    assert!(shadows("use self::types::*;", "String"));
    assert!(shadows("use crate::t::Duration::{self};", "Duration"));
    assert!(!shadows("use crate::Opaque as _;", "Opaque"));
    assert!(!shadows("use crate::time::Instant;", "Duration"));
    assert!(!shadows(
        "#[cfg(test)]\nmod tests {\n    use crate::time::Duration;\n}",
        "Duration"
    ));
}

#[test]
fn intrinsic_type_bindings_keep_generic_test_and_root_chain_controls() {
    assert!(
        TypeNameBindings::for_owner("fn score<usize>(n: usize) {}", "score", 1).shadows("usize")
    );
    assert!(!shadows_type_name(
        "#[cfg(test)] mod tests { type usize = u8; }",
        "usize"
    ));
    assert!(shadows_type_name(
        "use custom::core; use core::primitive::usize;",
        "usize"
    ));
    // In std/core/alloc iteration order this requires all three rounds.
    let bindings = TypeNameBindings::from_source(
        "mod alloc; use alloc::core; use core::std; use std::primitive::{usize, u32};",
    );
    assert!(bindings.shadows("usize"));
    assert!(bindings.shadows("u32"));
    assert!(!bindings.shadows("String"));
}

#[test]
fn intrinsic_generic_bindings_follow_the_selected_owner_scope() {
    for source in [
        "fn helper<usize>() {}\nfn score(n: usize) {}",
        "struct Other<usize>(usize); impl<usize> Other<usize> { fn helper() {} }\nfn score(n: usize) {}",
        "trait Other<usize> { fn helper() {} }\nfn score(n: usize) {}",
        "fn outer<T>() {\nfn score(n: usize) {}\n}",
        "fn outer<usize>() { mod nested {\nfn score(n: usize) {}\n} }",
        "use std::primitive::usize; fn helper<std, core, alloc>() {}\nfn score(n: usize) {}",
    ] {
        assert!(
            !TypeNameBindings::for_owner(source, "score", 2).shadows("usize"),
            "{source}"
        );
    }
    for (source, line) in [
        ("fn score<usize>(n: usize) {}", 1),
        ("fn score<r#usize>(n: r#usize) {}", 1),
        (
            "struct Cell<T>(T); impl<usize> Cell<usize> { fn score(n: usize) {} }",
            1,
        ),
        ("trait Cell<usize> { fn score(n: usize) {} }", 1),
        ("fn outer<usize>() {\nfn score(n: usize) {}\n}", 2),
        (
            "fn outer<usize>() { fn middle() {\nfn score(n: usize) {}\n} }",
            2,
        ),
    ] {
        assert!(
            TypeNameBindings::for_owner(source, "score", line).shadows("usize"),
            "{source}"
        );
    }
    for (source, name, line) in [
        ("fn score(n: usize) {}", "missing", 1),
        ("fn score(n: usize) {}", "score", 2),
        ("fn score(n: usize) {", "score", 1),
        (
            "mod a { fn score() {} } mod b { fn score() {} }",
            "score",
            1,
        ),
    ] {
        assert!(TypeNameBindings::for_owner(source, name, line).shadows("usize"));
    }
    assert!(
        !TypeNameBindings::for_owner("fn helper<usize>() {} fn score(n: usize) {}", "score", 1)
            .shadows("usize")
    );
}

/// #14230: the drill-in call shape reads the owner file as the index does.
/// A CRLF checkout no longer prints `\r` inside a multi-line parameter or
/// return type, and a leading BOM no longer fails the clean parse, so both
/// match the LF checkout's shape.
#[test]
fn owner_call_shape_reads_crlf_and_bom_like_the_lf_checkout() -> Result<(), String> {
    let lf = "pub fn total(\n    items: Vec<\n        u32,\n    >,\n) -> Option<\n    u32,\n> {\n    items.first().copied()\n}\n";
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-14230-call-shape-{stamp}"));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let shape_of = |text: &[u8]| -> Result<Option<String>, String> {
        std::fs::write(root.join("lib.rs"), text).map_err(|err| err.to_string())?;
        Ok(owner_call_shape_at_line(
            &root,
            std::path::Path::new("lib.rs"),
            8,
        ))
    };
    let expected = shape_of(lf.as_bytes())?;
    assert!(
        expected
            .as_deref()
            .is_some_and(|shape| shape.starts_with("total(items: Vec<")),
        "LF fixture names the owner: {expected:?}"
    );
    let crlf = lf.replace('\n', "\r\n");
    let crlf_shape = shape_of(crlf.as_bytes())?;
    assert_eq!(crlf_shape, expected, "CRLF checkout");
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(lf.as_bytes());
    assert_eq!(shape_of(&bom)?, expected, "BOM-prefixed file");
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #21393: every index and every printed test skeleton asks for the names a
/// file binds, so one run reads the file for them once.
#[test]
fn a_run_collects_the_type_names_of_a_file_once() {
    let source = "use other::String;\nstruct Vec;\nfn f(n: u32) -> u32 { n }\n";
    let count = || TYPE_NAME_COLLECTIONS.with(std::cell::Cell::get);
    let _scope = crate::analysis::syntax::run_memo::enter();
    let before = count();
    assert!(shadows_type_name(source, "Vec"));
    assert!(shadows_type_name(source, "String"));
    assert!(!shadows_type_name(source, "u32"));
    assert_eq!(count() - before, 1);
    // Another text is read on its own.
    assert!(!shadows_type_name("fn f() {}\n", "Vec"));
    assert_eq!(count() - before, 2);
}
