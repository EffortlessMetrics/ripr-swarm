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
        // #18620: only the construction itself binds the instance.
        ("const c = store.add(new Clamp(0, 10));", false),
        ("const c = wrap(new Clamp({ min: 0 }));", false),
        // A chained method may return the instance; a property read does not.
        ("const c = new Clamp(0, 10).with(3);", true),
        ("const c = new Clamp(0, 10)?.with(3);", true),
        ("const c = new Clamp(0, 10).child;", false),
        ("const c = wrap(new Clamp(0, 10).with(3));", false),
        ("const c = wrap(new Clamp(0, 10)) || fallback;", false),
        (
            "const c = flag ? store.add(new Clamp(0, 10)) : other;",
            false,
        ),
        // A conditional or logical arm can hold the instance.
        ("const c = new Clamp(0, 10) || fallback;", true),
        ("const c = flag ? fake : new Clamp(0, 10);", true),
        ("const c = cached ?? new Clamp(0, 10);", true),
        ("const c = a?.b ? new Clamp(0, 10) : fake;", true),
        ("const c = (flag ? fake : new Clamp(0, 10));", true),
        ("const c = (cached ?? new Clamp(0, 10));", true),
        ("const c = (flag ? new Clamp(0, 10) : fake).with(3);", true),
        ("const c = (flag ? new Clamp(0, 10) : fake).child;", false),
        ("const c = (flag ? new Clamp(0, 10) : fake);", true),
        ("const c = (flag ? new Clamp(0, 10) : fake) as Clamp;", true),
        ("const c = (flag ? new Clamp(0, 10) : fake)!;", true),
        // These return or name the instance itself.
        ("const c = Object.assign(new Clamp(0, 10), { n: 2 });", true),
        ("const c = Object.freeze(new Clamp(0, 10));", true),
        ("const c = Object.seal(new Clamp({ min: 0 }));", true),
        ("const c = <Clamp>new Clamp(0, 10);", true),
        ("const c = /* a ? b : c */ new Clamp(0, 10);", true),
        ("const c = (/* c */ new Clamp(0, 10));", true),
        // Only the first argument is returned.
        ("const c = Object.assign({}, new Clamp(0, 10));", false),
        ("const c = Object.assign(fake, new Clamp(0, 10));", false),
        (
            "const c = Object.assign(wrap(new Clamp(0, 10)), extra);",
            false,
        ),
        ("const c = Object.freeze(new Clamp(0, 10)).child;", false),
        ("const c = Object.keys(new Clamp(0, 10));", false),
        ("const c = store.Object.freeze(new Clamp(0, 10));", false),
        ("const c = <T>(x) => new Clamp(0, 10);", false),
        ("const c = { inner: new Clamp(0, 10), other: 1 };", false),
        ("const c = new Clamp<number>(0, 10);", true),
        ("const c = (flag ? fake : wrap(new Clamp(0, 10)));", false),
        ("const c = '?:' ? fake : wrap(new Clamp(0, 10));", false),
        ("const c = factory.new Clamp(0, 10);", false),
        ("const c = 'new Clamp(0, 10)';", false),
        ("const c = new Clamp(limits(0), new Range(1, 10));", true),
        ("const c = new Clamp({ min: 0, max: 10 });", true),
        ("const c = new Clamp(\n  0,\n  10,\n);", true),
        ("const c = await new Clamp(0, 10);", true),
        ("const c = (new Clamp(0, 10));", true),
        ("const c = new Clamp(0, 10)!;", true),
        ("const c = new Clamp(0, 10) as Clamp;", true),
        ("const c = new Clamp(0, 10), d = 2;", true),
    ];
    for (body, expected) in cases {
        let bound = !receiver_names_for_constructor_calls(body, &ctors).is_empty();
        assert_eq!(bound, expected, "{body}");
    }
    let ns = names(&["ns.Clamp"]);
    assert!(
        !receiver_names_for_constructor_calls("const c = new ns.Clamp(0, 10);", &ns).is_empty()
    );
    assert!(
        receiver_names_for_constructor_calls("const c = reg(new ns.Clamp(0, 10));", &ns).is_empty()
    );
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
