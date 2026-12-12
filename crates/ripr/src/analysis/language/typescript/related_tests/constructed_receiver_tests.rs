#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn declarations_after_statement_boundaries_bind_receivers() {
    let ctors = names(&["Clamp"]);
    let cases = [
        ("const c = new Clamp(0, 10);", true),
        (
            "it('a', () => { const c = new Clamp(0, 10); c.limit(1); });",
            true,
        ),
        ("setup(); let c = new Clamp(0, 10);", true),
        ("const c = new Other(0, 10);", false),
        ("// const c = new Clamp(0, 10);", false),
        ("const c = makeClamp(); // new Clamp(0, 10)", false),
        ("const c = makeClamp() // new Clamp(0, 10)", false),
    ];
    for (body, expected) in cases {
        let bound = !receiver_names_for_constructor_calls(body, &ctors).is_empty();
        assert_eq!(bound, expected, "{body}");
    }
}

#[test]
fn inline_new_member_call_requires_the_named_class_and_method() {
    let ctors = names(&["Clamp"]);
    let cases = [
        ("expect(new Clamp(0, 10).limit(50)).toBe(10)", true),
        (
            "expect(new Clamp(clampArgs(1), 10)?.limit(50)).toBe(10)",
            true,
        ),
        ("expect(new Clamp(0, 10).other(50)).toBe(10)", false),
        ("expect(new Clamp(0, 10).limits(50)).toBe(10)", false),
        ("expect(new Other(0, 10).limit(50)).toBe(10)", false),
        ("expect(new Clamp(0, 10)).toBeDefined()", false),
        ("expect(new Clamp(0, 10) .limit(50))", true),
        ("expect(new Clamp(0, 10)\n    .limit(50))", true),
        ("expect(new Clamp(0, 10) .limits(50))", false),
        ("expect(factory.new Clamp(0, 10).limit(50))", false),
        ("// new Clamp(0, 10).limit(50)", false),
        ("setup(); // new Clamp(0, 10).limit(50)", false),
        ("go('//'); expect(new Clamp(0, 10).limit(50))", true),
    ];
    for (body, expected) in cases {
        assert_eq!(
            contains_inline_new_member_call(body, &ctors, "limit"),
            expected,
            "{body}"
        );
    }
}

#[test]
fn generic_constructor_matchers_agree_with_plain_constructor() {
    let ctors = vec!["C".to_string()];
    assert!(contains_new_constructor_call("x = new C<number>(2)", "C"));
    assert!(!contains_new_constructor_call("x = new C<a + b>(2)", "C"));
    assert!(!contains_new_constructor_call(
        "x = new CFactory<T>(2)",
        "C"
    ));
    assert!(declared_by_direct_construction(
        "const c = new C<number>(2);\nc.m();",
        "c",
        &ctors
    ));
    assert!(!declared_by_direct_construction(
        "const c = new C<a + b>(2);\nc.m();",
        "c",
        &ctors
    ));
    assert!(receiver_initializer_is_exact_constructor(
        "const c = new C<number>(2);",
        "c",
        &ctors
    ));
    assert!(!receiver_initializer_is_exact_constructor(
        "const c = new C<T(2);",
        "c",
        &ctors
    ));
}
