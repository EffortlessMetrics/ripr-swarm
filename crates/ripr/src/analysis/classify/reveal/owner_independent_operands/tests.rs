use super::*;

/// A test body holding `lets` and then `assertion`, as the classifier sees it.
fn body(lets: &str, assertion: &str) -> String {
    format!("{{\n    let mut c = Bag::new();\n    c.add(20);\n    {lets}\n    {assertion}\n}}")
}

fn independent(lets: &str, assertion: &str) -> bool {
    compares_only_owner_independent_values(assertion, &body(lets, assertion))
}

#[test]
fn literal_values_and_fresh_literal_locals_are_owner_independent() {
    let fresh = "let other = Bag { items: vec![20] };";
    for (lets, assertion) in [
        (
            fresh,
            r#"assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]));"#,
        ),
        (fresh, "assert_eq!(other.items, vec![20]);"),
        (fresh, "assert_eq!(other, Bag { items: vec![20] });"),
        (
            fresh,
            r#"assert_eq!(format!("{:?}", other), format!("{:?}", Bag { items: vec![20] }));"#,
        ),
        (
            fresh,
            r#"assert_eq!(format!("{:?}", other.items), "[20]");"#,
        ),
        (
            "let seed = vec![20];\n    let other = Bag { items: seed };",
            "assert_eq!(other.items, vec![20]);",
        ),
        // A move of such a local is the same fresh value.
        (
            "let other = Bag { items: vec![20] };\n    let moved = other;",
            "assert_eq!(moved.items, vec![20]);",
        ),
        // An initializer string without a capture.
        (
            r#"let shown = format!("{:?}", vec![20]);"#,
            r#"assert_eq!(shown, "[20]");"#,
        ),
        ("", "assert_eq!(vec![20], vec![20]);"),
        ("", "assert_eq!(Some(String::new()), None);"),
    ] {
        assert!(
            independent(lets, assertion),
            "`{lets}` then `{assertion}` compares only owner-independent values"
        );
    }
}

/// #20024: the helper assertion, with the helper held in a closure that
/// stands in for the same-file callee resolver.
fn via_helper(helper: &str, test_body: &str, assertion: &str) -> bool {
    compares_only_owner_independent_values_via_helper(assertion, test_body, &|name| {
        if name == "check" {
            vec![helper.to_string()]
        } else {
            Vec::new()
        }
    })
}

#[test]
fn a_helper_parameter_bound_to_a_fresh_local_is_owner_independent() {
    let assertion = r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", vec![20]));"#;
    let helper = format!("fn check(b: &Bag) {{\n    {assertion}\n}}");
    let test = "{\n    let mut c = Bag::new();\n    c.add(20);\n    let other = Bag { items: vec![20] };\n    check(&other);\n}";
    assert!(via_helper(&helper, test, assertion));
    // The receiver itself at the call keeps the plain verdict.
    let owner_at_call = "{\n    let mut c = Bag::new();\n    c.add(20);\n    check(&c);\n}";
    assert!(!via_helper(&helper, owner_at_call, assertion));
}

#[test]
fn a_helper_parameter_named_outside_its_assertion_keeps_the_plain_verdict() {
    let assertion = "assert_eq!(b.items, vec![20]);";
    let helper = "fn check(b: &Bag) {\n    let shown = b.clone();\n    assert_eq!(b.items, vec![20]);\n    let _ = shown;\n}";
    let test = "{\n    let other = Bag { items: vec![20] };\n    check(&other);\n}";
    assert!(!via_helper(helper, test, assertion));
}

#[test]
fn any_value_that_may_hold_the_owner_state_keeps_the_plain_verdict() {
    let fresh = "let other = Bag { items: vec![20] };";
    for (lets, assertion) in [
        // The receiver itself, a move or copy of it, and a value built from it.
        ("", "assert_eq!(c.items, vec![20]);"),
        (
            "let d = c;",
            r#"assert_eq!(format!("{:?}", d.items), format!("{:?}", vec![20]));"#,
        ),
        (
            "let other = Bag { items: c.items.clone() };",
            "assert_eq!(other.items, vec![20]);",
        ),
        (
            "let other = Bag { items: vec![20], ..c };",
            "assert_eq!(other.items, vec![20]);",
        ),
        // A call, a method, a path, a constant or an unknown macro.
        ("", "assert_eq!(make_bag(20).items, vec![20]);"),
        (fresh, "assert_eq!(other.items.clone(), vec![20]);"),
        ("", "assert_eq!(Bag::new().items, vec![20]);"),
        ("", "assert_eq!(BAG.items, vec![20]);"),
        ("", r#"assert_eq!(dbg!(vec![20]), vec![20]);"#),
        // An inline capture names a value inside the masked string.
        ("", r#"assert_eq!(format!("{c:?}"), String::new());"#),
        (
            fresh,
            r#"assert_eq!(format!("{other:?}"), format!("{:?}", c));"#,
        ),
        // An inline capture in a local's initializer, and one naming a
        // non-ASCII receiver.
        (
            r#"let shown = format!("{c:?}");"#,
            "assert_eq!(shown, String::new());",
        ),
        (
            "let mut σ = Bag::new();\n    σ.add(20);",
            r#"assert_eq!(format!("{σ:?}"), String::new());"#,
        ),
        // A local the test also hands to a call, declares twice, binds `mut`,
        // annotates or never binds.
        (
            "let other = Bag { items: vec![20] };\n    c.merge(&other);",
            "assert_eq!(other.items, vec![20]);",
        ),
        (
            "let other = Bag { items: vec![1] };\n    let other = Bag { items: vec![20] };",
            "assert_eq!(other.items, vec![20]);",
        ),
        (
            "let mut other = Bag { items: vec![20] };",
            "assert_eq!(other.items, vec![20]);",
        ),
        (
            "let other: Bag = Bag { items: vec![20] };",
            "assert_eq!(other.items, vec![20]);",
        ),
        ("", "assert_eq!(unbound.items, vec![20]);"),
        // Not a two-operand equality.
        (fresh, "assert!(other.items.is_empty());"),
    ] {
        assert!(
            !independent(lets, assertion),
            "`{lets}` then `{assertion}` may compare the owner's state"
        );
    }
}
