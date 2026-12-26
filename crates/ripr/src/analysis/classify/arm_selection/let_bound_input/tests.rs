use super::let_bound_tuple;

/// Resolves `name` for an assertion on the body's last statement line: the
/// offset where the closing line starts.
fn at_end(body: &str, name: &str) -> Option<String> {
    let before = body.rfind('\n').unwrap_or(body.len());
    let_bound_tuple(body, name, before)
}

#[test]
fn a_name_bound_once_to_a_tuple_literal_reads_as_it() {
    let body = "fn t() {\n    let a = (3, None);\n    let b = (0, Some(0));\n    assert_eq!(mul(a, b), (0, Some(0)));\n}";
    assert_eq!(at_end(body, "a").as_deref(), Some("(3, None)"));
    assert_eq!(at_end(body, "b").as_deref(), Some("(0, Some(0))"));
}

#[test]
fn a_rebound_mutable_or_computed_name_does_not_resolve() {
    let shadowed = "fn t() {\n    let a = (3, None);\n    let a = (3, Some(1));\n    f(a);\n}";
    assert_eq!(at_end(shadowed, "a"), None);
    let pattern = "fn t() {\n    let a = (3, None);\n    if let Some(a) = g() { f(a); }\n}";
    assert_eq!(at_end(pattern, "a"), None);
    let closure = "fn t() {\n    let a = (3, None);\n    let h = |a: (u8, u8)| f(a);\n}";
    assert_eq!(at_end(closure, "a"), None);
    let mutable = "fn t() {\n    let mut a = (3, None);\n    a.1 = Some(0);\n    f(a);\n}";
    assert_eq!(at_end(mutable, "a"), None);
    let computed = "fn t() {\n    let a = make();\n    f(a);\n}";
    assert_eq!(at_end(computed, "a"), None);
    let unbound = "fn t() {\n    f(a);\n}";
    assert_eq!(at_end(unbound, "a"), None);
}

#[test]
fn a_binding_outside_the_call_scope_does_not_resolve() {
    // #17694 review: a tuple bound in a disjoint block is not the value an
    // assertion in a later block passes, here an imported constant.
    let disjoint = "fn t() {\n    {\n        let a = (3, None);\n    }\n    {\n        use fixtures::OTHER as a;\n        assert_eq!(mul(a, b), expected);\n    }\n}";
    assert_eq!(at_end(disjoint, "a"), None);
    // Without the import the nested binding is still out of the later
    // block's scope.
    let nested = "fn t() {\n    {\n        let a = (3, None);\n    }\n    assert_eq!(mul(a, b), expected);\n}";
    assert_eq!(at_end(nested, "a"), None);
    // A top-level binding the import shadows in the assertion's block.
    let renamed = "fn t() {\n    let a = (3, None);\n    {\n        use fixtures::OTHER as a;\n        assert_eq!(mul(a, b), expected);\n    }\n}";
    assert_eq!(at_end(renamed, "a"), None);
    let imported = "fn t() {\n    let a = (3, None);\n    {\n        use fixtures::a;\n        assert_eq!(mul(a, b), expected);\n    }\n}";
    assert_eq!(at_end(imported, "a"), None);
    let item = "fn t() {\n    let a = (3, None);\n    {\n        const a: (u8, Option<u8>) = (0, None);\n        assert_eq!(mul(a, b), expected);\n    }\n}";
    assert_eq!(at_end(item, "a"), None);
}

#[test]
fn a_binding_after_the_assertion_does_not_resolve() {
    let body = "fn t() {\n    assert_eq!(mul(a, b), expected);\n    let a = (3, None);\n}";
    let before = body.find("    assert_eq!").unwrap_or(0);
    assert_eq!(let_bound_tuple(body, "a", before), None);
    // The same body read at its end resolves, so only the position refuses.
    assert_eq!(at_end(body, "a").as_deref(), Some("(3, None)"));
}
