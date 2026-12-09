#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

#[test]
fn single_expect_statement_accepts_only_one_expect_chain() {
    for body in [
        "{ expect(f(x)).toBe(y); }",
        "expect(f(x)).toEqual(y)",
        "{ await expect(f(x)).resolves.toBe(y) }",
        "{ return expect(f(x)).not.toBe(y); }",
        "{ // a plain note\n expect(f(x)).toBe(y); }",
        "{ /* a plain note */ expect(f(x)).toBe(y); }",
        "{ expect(f(a)).toBe(y) // note\n }",
        "{ expect(f(x)).toBe(y); /* note */ }",
        "{ /* a */ expect(f(x)) /* b */ .toBe(y); // c\n }",
    ] {
        assert!(single_expect_statement(body), "{body}");
    }
    for body in [
        "{ Object.assign(a, b); expect(f(a)).toBe(y); }",
        "{ fix(a)\n expect(f(a)).toBe(y) }",
        "{ expect(f(a)).toBe(y); expect(g(a)).toBe(y); }",
        "{ const z = 1; expect(f(a)).toBe(z); }",
        "{ if (a) expect(f(a)).toBe(y); }",
        "{ \"s\"; expect(f(a)).toBe(y); }",
        "{ expect(f(a)).toBe(y) /* open }",
        "{ expect(f(a)).toBe(y); // note\n g(a); }",
        "{ expect(f(a)).toBe(y) // note\n g(a) }",
        "{ \"//x\"; expect(f(a)).toBe(y); }",
        "{ }",
        "{ foo(expect(f(a)).toBe(y)); }",
    ] {
        assert!(!single_expect_statement(body), "{body}");
    }
}

#[test]
fn container_read_needs_a_word_bounded_direct_expect_or_matcher() {
    let direct = |body: &str, key: &str| {
        let at = body.find(key).unwrap_or(0);
        let open = body[..at].rfind('(');
        container_read_is_direct(body, at, at + key.len(), open)
    };
    assert!(direct("expect(f(t.input)).toEqual(1)", "t.input"));
    assert!(direct("expect(f(1)).toEqual(t.out)", "t.out"));
    assert!(!direct("myexpect(f(t.input)).toEqual(1)", "t.input"));
    assert!(!direct("x.expect(f(t.input)).toEqual(1)", "t.input"));
    assert!(!direct("expect(f(g(t.input))).toEqual(1)", "t.input"));
    assert!(!direct("expect(f((t.input).pop())).toEqual(1)", "t.input"));
}

/// #14089: the callee scan stopped on a non-ASCII identifier char and
/// the slice began one byte later, inside it.
#[test]
fn container_read_under_a_non_ascii_callee_is_direct() {
    for callee in ["größe", "prüfe", "owner"] {
        let body = format!("expect({callee}(t.out)).toEqual(1)");
        let read_start = body.find("t.out").unwrap_or(0);
        assert!(read_start > 0, "{body}");
        assert!(
            container_read_is_direct(
                &body,
                read_start,
                read_start + "t.out".len(),
                Some(read_start - 1)
            ),
            "{body}"
        );
    }
}
