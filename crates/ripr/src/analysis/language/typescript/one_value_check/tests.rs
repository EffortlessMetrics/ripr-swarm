use super::{arrow_results, with_empty_values_named};

#[test]
fn an_arrow_result_is_read_only_beside_an_unchanged_head() {
    assert_eq!(
        arrow_results("const f = (x) => x > 1;", "const f = (x) => x > 2;"),
        Some(("x > 1", "x > 2"))
    );
    for (old, new) in [
        ("const f = (x) => x;", "const f = (y) => x;"),
        ("const f = (x) => { a(x); };", "const f = (x) => { b(x); };"),
        ("const f = (x) => (y) => x;", "const f = (x) => (y) => y;"),
        ("return 1;", "return 2;"),
    ] {
        assert_eq!(arrow_results(old, new), None, "{old}");
    }
}

#[test]
fn an_empty_value_is_named_only_where_it_stands_alone() {
    for (expression, named) in [
        ("null", Some("'<null>'")),
        ("a ? undefined : null", Some("a ? '<undefined>' : '<null>'")),
        ("'null'", Some("'null'")),
        ("nullable", Some("nullable")),
        ("a ?? null", None),
        ("null + 1", None),
        ("typeof undefined", None),
    ] {
        assert_eq!(
            with_empty_values_named(expression).as_deref(),
            named,
            "{expression}"
        );
    }
}
