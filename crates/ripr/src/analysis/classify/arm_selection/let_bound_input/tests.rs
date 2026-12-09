use super::let_bound_tuple;

#[test]
fn a_name_bound_once_to_a_tuple_literal_reads_as_it() {
    let body = "fn t() {\n    let a = (3, None);\n    let b = (0, Some(0));\n    assert_eq!(mul(a, b), (0, Some(0)));\n}";
    assert_eq!(let_bound_tuple(body, "a").as_deref(), Some("(3, None)"));
    assert_eq!(let_bound_tuple(body, "b").as_deref(), Some("(0, Some(0))"));
}

#[test]
fn a_rebound_mutable_or_computed_name_does_not_resolve() {
    let shadowed = "fn t() {\n    let a = (3, None);\n    let a = (3, Some(1));\n    f(a);\n}";
    assert_eq!(let_bound_tuple(shadowed, "a"), None);
    let pattern = "fn t() {\n    let a = (3, None);\n    if let Some(a) = g() { f(a); }\n}";
    assert_eq!(let_bound_tuple(pattern, "a"), None);
    let closure = "fn t() {\n    let a = (3, None);\n    let h = |a: (u8, u8)| f(a);\n}";
    assert_eq!(let_bound_tuple(closure, "a"), None);
    let mutable = "fn t() {\n    let mut a = (3, None);\n    a.1 = Some(0);\n    f(a);\n}";
    assert_eq!(let_bound_tuple(mutable, "a"), None);
    let computed = "fn t() {\n    let a = make();\n    f(a);\n}";
    assert_eq!(let_bound_tuple(computed, "a"), None);
    let unbound = "fn t() {\n    f(a);\n}";
    assert_eq!(let_bound_tuple(unbound, "a"), None);
}
