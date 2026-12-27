use super::{arrow_results, may_be, returned_texts, with_empty_values_named};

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

#[test]
fn an_earlier_return_of_another_literal_is_not_the_checked_value() {
    let returned = returned_texts(
        "if (a) return null;\nif (b) return 'x;y'\nif (c) { return }\nconst returned = 'return 5';\n",
    );
    assert_eq!(returned, ["null", "'x;y'", ""]);
    for (value, expected, same) in [
        ("null", "null", true),
        ("0", "null", false),
        ("'a'", "null", false),
        ("'a' && b", "null", true),
        ("", "undefined", true),
        ("", "null", false),
        ("false", "true", false),
        ("open(a)", "true", true),
    ] {
        assert_eq!(may_be(value, expected), same, "{value} beside {expected}");
    }
}
