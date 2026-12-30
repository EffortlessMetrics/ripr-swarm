#![cfg(not(ripr_lib_test_skip = "analysis::classify::transitive_reach"))]
use super::calls_only_std_namesake;
use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, SharedFactSlice};
use crate::domain::SymbolId;
use std::path::PathBuf;

fn function(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::caller".to_string()),
        name: "caller".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 1,
        body: body.to_string().into(),
        calls: SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: SharedFactSlice::empty(),
        let_bindings: SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn std_only(body: &str, method: &str) -> bool {
    calls_only_std_namesake(&function(body), method, "Error", |_| false)
}

#[test]
fn a_call_on_a_standard_value_is_a_namesake() {
    for (body, method) in [
        (
            "fn f(a: &[u32]) -> Vec<u32> { a.iter().cloned().collect() }",
            "cloned",
        ),
        (
            "fn f(a: &[u32]) {\n    a.iter()\n        .map(|n| n + 1)\n        .len();\n}",
            "len",
        ),
        ("fn f(text: &str) -> usize { text.len() }", "len"),
        (
            "fn f(text: &'static mut String) -> S { S { end: text.len() } }",
            "len",
        ),
        ("fn f(items: Vec<Error>) -> usize { items.len() }", "len"),
        (
            "fn f(rows: &[Error; 3]) -> usize { rows.len() /* e.len() */ }",
            "len",
        ),
    ] {
        assert!(std_only(body, method), "{body}");
    }
}

#[test]
fn a_receiver_that_may_be_the_owner_keeps_the_path() {
    for (body, method) in [
        (
            "fn f(e: Error<&str>) -> Error<String> { e.cloned() }",
            "cloned",
        ),
        ("fn f(a: &[Error<&str>]) { a[0].cloned(); }", "cloned"),
        (
            "fn f(a: &[u32], e: Error<&str>) { a.iter().cloned(); e.cloned(); }",
            "cloned",
        ),
        (
            "fn f(a: &[u32]) { a.iter().cloned(); run(Error::cloned); }",
            "cloned",
        ),
        ("fn f(a: &[u32]) { a.iter().next().cloned(); }", "cloned"),
        ("fn f(a: &[u32]) { iter().cloned(); }", "cloned"),
        ("fn f(b: Box<Error>) { b.len(); }", "len"),
        ("fn f(text: &str) { self.text.len(); }", "len"),
        (
            "fn f(text: &str) { let text = read(text); text.len(); }",
            "len",
        ),
        (
            "fn f(text: &str) { for text in errors() { text.len(); } }",
            "len",
        ),
        (
            "fn f(text: &str) { errors().map(|text| text.len()); }",
            "len",
        ),
        (
            "fn f(text: &str) { match read() { Some(text) => text.len(), None => 0 }; }",
            "len",
        ),
        ("fn f(text: &str) { text.len; }", "len"),
        ("fn f(text: &str) { 0..len(); }", "len"),
        ("fn f(text: &str) {}", "len"),
    ] {
        assert!(!std_only(body, method), "{body}");
    }
}

#[test]
fn a_workspace_type_or_method_of_a_standard_name_keeps_the_path() {
    let text = function("fn f(text: &String) -> usize { text.len() }");
    assert!(calls_only_std_namesake(&text, "len", "Error", |_| false));
    assert!(!calls_only_std_namesake(&text, "len", "String", |_| false));

    let items = function("fn f(a: &Bag) { a.iter().cloned(); }");
    assert!(calls_only_std_namesake(&items, "cloned", "Error", |_| {
        false
    }));
    assert!(!calls_only_std_namesake(
        &items,
        "cloned",
        "Error",
        |name| name == "iter"
    ));
}
