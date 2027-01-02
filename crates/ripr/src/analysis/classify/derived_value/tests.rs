use super::*;

fn derives(statements: &str, assertion: &str) -> bool {
    derives_in(&format!("fn t() {{ {statements} {assertion} }}"), assertion)
}

fn derives_in(test_body: &str, assertion: &str) -> bool {
    let is_source = |name: &str| name == "build";
    let carrying = carrying_locals(test_body, &is_source);
    asserted_value_may_derive(&carrying, assertion, &is_source)
}

#[test]
fn a_value_passed_on_through_locals_may_derive_from_the_call() {
    let read = "assert_eq!(d.cap, 4);";
    for statements in [
        "let c = build(3); let d = wrap(c);",
        "let c = build(3); let d = wrap(&c);",
        "let c = build(3); let d = c.off();",
        "let c = build(3); let e = c.clone(); let d = wrap(e);",
        "let c = build(3).unwrap(); let d = wrap(c);",
        "let v = vec![build(3)]; let d = wrap(v);",
        "let mut v = Vec::new(); v.push(build(3)); let d = wrap(v);",
        "let c = build(3); let mut d = Rec::default(); fill(&mut d, c);",
        "let d; let c = build(3); d = wrap(c);",
        "let Ok(c) = s.build(3) else { return; }; let d = wrap(c);",
    ] {
        assert!(derives(statements, read), "{statements}");
    }
    for assertion in [
        "for c in [build(3)] { let d = wrap(c); assert_eq!(d.cap, 4); }",
        "match build(3) { c => { let d = wrap(c); assert_eq!(d.cap, 4); } }",
        "build(3).into_iter().for_each(|c| { let d = wrap(c); assert_eq!(d.cap, 4); });",
    ] {
        assert!(
            derives_in(&format!("fn t() {{ {assertion} }}"), read),
            "{assertion}"
        );
    }
}

#[test]
fn a_value_no_local_carries_does_not_derive_from_the_call() {
    for (statements, assertion) in [
        (
            "let c = build(3); let d = alt(3); assert!(c.on);",
            "assert_eq!(d.cap, 4);",
        ),
        (
            "let _ = build(3); let c = alt(3); let d = wrap(c);",
            "assert_eq!(d.cap, 4);",
        ),
        ("build(3);", "assert_eq!(alt(3).cap, 4);"),
        // A field or a method that shares the local's name is not the local.
        ("let c = build(3); let d = alt(3);", "assert_eq!(d.c, 4);"),
        // The message is formatted after the comparison.
        (
            "let c = build(3); let d = alt(3);",
            "assert_eq!(d.cap, 4, \"{:?}\", c);",
        ),
    ] {
        assert!(!derives(statements, assertion), "{statements} {assertion}");
    }
}

#[test]
fn the_name_of_the_function_around_the_assertion_is_no_call() {
    let carrying = BTreeSet::new();
    let is_source = |name: &str| name == "read";
    assert!(!asserted_value_may_derive(
        &carrying,
        "assert_eq!(other(3), 4);",
        &is_source
    ));
    assert!(asserted_value_may_derive(
        &carrying,
        "assert_eq!(read(3), 4);",
        &is_source
    ));
}
