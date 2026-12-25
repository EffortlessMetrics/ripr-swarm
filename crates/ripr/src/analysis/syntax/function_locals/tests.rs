use super::{may_bind_a_function, with_function_locals_named};
use crate::analysis::syntax::nesting::parse_source_file_checked;

/// The body of one test, read with its function locals named.
fn read(body: &str) -> Option<String> {
    let text = format!("fn test() {{\n{body}\n}}\n");
    let may_bind = may_bind_a_function(&text);
    let (parse, errors) = parse_source_file_checked(&text);
    assert_eq!(errors, 0, "{text}");
    let named = with_function_locals_named(&parse.tree(), &text, |_| true)?;
    assert!(may_bind, "{text}");
    // Reading the result again changes nothing.
    let (again, _) = parse_source_file_checked(&named);
    assert_eq!(
        with_function_locals_named(&again.tree(), &named, |_| true),
        None,
        "{named}"
    );
    assert_eq!(named.lines().count(), text.lines().count(), "{named}");
    Some(named)
}

#[test]
fn a_local_that_only_stands_for_a_function_is_read_as_the_function() {
    for (body, expected) in [
        (
            "let f = Meter::cost;\nassert_eq!(f(2, 3), Some(6));\nassert_eq!(f(0, 1), None);",
            "assert_eq!(Meter::cost(2, 3), Some(6));\nassert_eq!(Meter::cost(0, 1), None);",
        ),
        (
            "let f = cost;\nlet got = f(2);\nassert!(got == 3);",
            "let got = cost(2);",
        ),
        (
            "let f = super::cost;\nassert_eq!(3, f (2));",
            "assert_eq!(3, super::cost (2));",
        ),
        (
            "let f = cost;\nfor n in 0..3 { assert_eq!(f(f(n)), n, \"row {}\", f(n)); }",
            "assert_eq!(cost(cost(n)), n, \"row {}\", cost(n));",
        ),
        ("let f = cost;\nassert!(!(f(1)));", "assert!(!(cost(1)));"),
        (
            "let f = cost;\nassert_eq!(vec![f(1)], [2]);",
            "assert_eq!(vec![cost(1)], [2]);",
        ),
        (
            "let (a, f) = (1, 2);\nlet g = crate::meter::cost;\nassert_eq!(g(a), f);",
            "assert_eq!(crate::meter::cost(a), f);",
        ),
        (
            "let f\n    = cost;\nassert_eq!(f(2), 3);",
            "assert_eq!(cost(2), 3);",
        ),
    ] {
        let named = read(body);
        assert!(
            named.as_ref().is_some_and(|named| named.contains(expected)),
            "{named:?}"
        );
    }
}

#[test]
fn a_local_that_may_stand_for_anything_else_keeps_its_text() {
    for body in [
        // Not a plain binding to a function's path.
        "let mut f = cost;\nassert_eq!(f(2), 3);",
        "let f = cost::<u8>;\nassert_eq!(f(2), 3);",
        "let f = |n| cost(n);\nassert_eq!(f(2), 3);",
        "let f: fn(u8) -> u8 = cost;\nassert_eq!(f(2), 3);",
        "let f = COST;\nassert_eq!(f(2), 3);",
        "let f = Meter::Cost;\nassert_eq!(f(2), 3);",
        "let _f = cost;",
        "if true { let f = cost; assert_eq!(f(2), 3); }",
        // The name, or the path, may stand for something else.
        "let f = cost;\nlet f = other;\nassert_eq!(f(2), 3);",
        "let f = cost;\nlet g = |f: fn(u8) -> u8| f(2);\nassert_eq!(g(other), 3);",
        "let f = cost;\nif let Some(f) = table() { assert_eq!(f(2), 3); }",
        "let cost = other;\nlet f = cost;\nassert_eq!(f(2), 3);",
        "let f = cost;\n{ use other::cost; assert_eq!(f(2), 3); }",
        "use other::*;\nlet f = cost;\nassert_eq!(f(2), 3);",
        "let f = cost;\nfn f(n: u8) -> u8 { n }\nassert_eq!(f(2), 3);",
        "let f = cost;\nfn g() -> u8 { f(2) }\nassert_eq!(g(), 3);",
        "assert_eq!(f(2), 3);\nlet f = cost;",
        // Not only called.
        "let f = cost;\nassert_eq!(f(2), 3);\nassert_eq!(rows().map(f), [3]);",
        "let f = cost;\nassert_eq!(meter.f(2), 3);\nassert_eq!(f(2), 3);",
        // A macro may read the call as something else.
        "let f = cost;\ncheck!(f(2) == 3);",
        "let f = cost;\nassert_eq!(stringify!(f(2)), \"f(2)\");",
        "let f = cost;\nother::assert_eq!(f(2), 3);",
    ] {
        assert_eq!(read(body), None, "{body}");
    }
}
