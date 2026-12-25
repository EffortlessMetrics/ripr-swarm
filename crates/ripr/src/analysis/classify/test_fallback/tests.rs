use super::expects_fallback;

fn reads(lets: &str, assertion: &str) -> bool {
    expects_fallback(
        &format!("fn t() {{\n    {lets}\n    {assertion}\n}}"),
        assertion,
        None,
    )
    .unwrap_or(false)
}

#[test]
fn the_expected_value_is_the_fallback() {
    for (lets, assertion) in [
        (
            "",
            "assert_eq!(parse(\"1\").err().unwrap_or(E::Minus), E::Minus);",
        ),
        (
            "",
            "assert_eq!(E::Minus, parse(\"1\").err().unwrap_or(E :: Minus));",
        ),
        (
            "",
            "assert_eq!(parse(\"1\").unwrap_or_else(|_| 7), 7, \"message\");",
        ),
        (
            "let e = parse(\"1\").err().unwrap_or(E::Minus);",
            "assert_eq!(e, E::Minus);",
        ),
    ] {
        assert!(reads(lets, assertion), "{lets} {assertion}");
    }
}

#[test]
fn another_expected_value_or_reading_is_left_alone() {
    for (lets, assertion) in [
        (
            "",
            "assert_eq!(parse(\"1\").err().unwrap_or(E::Other), E::Minus);",
        ),
        ("", "assert_eq!(parse(\"1\").unwrap_or(7) + 1, 7);"),
        ("", "assert_ne!(parse(\"1\").unwrap_or(7), 7);"),
        ("", "assert_eq!(parse(\"1\").unwrap(), 7);"),
        (
            "let mut e = parse(\"1\").unwrap_or(7);\n    e += 1;",
            "assert_eq!(e, 7);",
        ),
    ] {
        assert!(!reads(lets, assertion), "{lets} {assertion}");
    }
}
