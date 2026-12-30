#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! What the methods answer, beside what Python answers.

use super::{Value, method};

fn text(of: &str, name: &str, arguments: &[Value]) -> String {
    method(of, name, arguments)
        .and_then(|value| value.repr())
        .unwrap_or_default()
}

/// The expected texts are what CPython 3.12 prints.
#[test]
fn methods_answer_as_python_does() {
    let word = |text: &str| Value::Str(text.to_string());
    for (of, name, arguments, expected) in [
        ("ab c1d it's", "title", vec![], "\"Ab C1D It'S\""),
        ("aB1", "swapcase", vec![], "'Ab1'"),
        ("ab", "ljust", vec![Value::Int(4)], "'ab  '"),
        ("ab", "rjust", vec![Value::Int(4), word("0")], "'00ab'"),
        ("ab", "center", vec![Value::Int(5)], "'  ab '"),
        ("abc", "center", vec![Value::Int(6)], "' abc  '"),
        ("abc", "center", vec![Value::Int(-1)], "'abc'"),
        ("abab", "rindex", vec![word("b")], "3"),
        ("abab", "index", vec![word("x")], ""),
        (
            "a,b,c",
            "rsplit",
            vec![word(","), Value::Int(1)],
            "['a,b', 'c']",
        ),
        ("a,b", "rsplit", vec![word(",")], "['a', 'b']"),
        ("a\nb\n\n", "splitlines", vec![], "['a', 'b', '']"),
        ("", "splitlines", vec![], "[]"),
        ("a\rb", "splitlines", vec![], ""),
    ] {
        assert_eq!(text(of, name, &arguments), expected, "{of:?}.{name}");
    }
}
