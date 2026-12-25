#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::*;
use crate::analysis::rust_index::summarize_file;

#[test]
fn reads_only_an_exact_bare_or_propagated_call_statement() {
    for text in [
        "    check(actual, expected);",
        "    check(actual, expected)?;",
    ] {
        assert_eq!(
            call_arguments(text, "check"),
            Some(vec!["actual".to_string(), "expected".to_string()]),
            "{text}"
        );
    }
    for (text, name) in [
        ("let _ = check(a, b);", "check"),
        ("let _ = check(a, b)?;", "check"),
        ("m::check(a, b)?;", "check"),
        ("check(a, b)?; check(b, a)?;", "check"),
        ("recheck(a, b)?;", "check"),
        ("check(a, b)?.pipe();", "check"),
    ] {
        assert_eq!(call_arguments(text, name), None, "{text}");
    }
}

#[test]
fn reads_a_template_around_one_placeholder() {
    let operand = r#"format!("{{\"score\":{}}}", score(2))"#;
    assert_eq!(
        rendered_template_call(operand, r#""{\"score\":4}""#),
        Some("score(2)")
    );
    assert_eq!(
        rendered_template_call(r#"format!("{:?}", f(1))"#, r#""7""#),
        Some("f(1)")
    );
    for (operand, expected) in [
        // The expected text does not hold the template's text.
        (operand, r#""{\"total\":4}""#),
        // An empty middle, or NaN, names no single value.
        (operand, r#""{\"score\":}""#),
        (operand, r#""{\"score\":NaN}""#),
        // Two placeholders, positional and formatted placeholders.
        (r#"format!("{}{}", f(1), f(2))"#, r#""12""#),
        (r#"format!("{0}", f(1))"#, r#""1""#),
        (r#"format!("{:>3}", f(1))"#, r#""  1""#),
        (r#"format!("{x}")"#, r#""1""#),
        // Escapes other than quote and backslash.
        (r#"format!("a\n{}", f(1))"#, r#""a\n1""#),
        (r#"format!(r"{}", f(1))"#, r#""1""#),
        // A transform chained after the rendering.
        (r#"format!("{}", f(1)).len().to_string()"#, r#""1""#),
        (r#"format!("{}", f(12)).replace("6", "2")"#, r#""12""#),
        (r#"format!("w{}", f(1)).trim_start_matches('w')"#, r#""w1""#),
        (r#"format!("{}", f(1)) + &g()"#, r#""1""#),
        (r#"format!("{}", f(1))("{}", g(2))"#, r#""2""#),
    ] {
        assert_eq!(rendered_template_call(operand, expected), None, "{operand}");
    }
}

#[test]
fn reads_only_literal_expected_values() {
    let plain = RustIndex::default();
    for (operand, literal) in [
        ("4", "4"),
        ("-1.5", "-1.5"),
        ("'x'", "'x'"),
        ("true", "true"),
        (r#""a\"b""#, r#""a\"b""#),
        (r#"String::from("4")"#, r#""4""#),
    ] {
        assert_eq!(
            expected_literal(operand, &plain).as_deref(),
            Some(literal),
            "{operand}"
        );
    }
    for operand in [
        "four",
        "score(2)",
        "-four",
        r#""4".to_string()"#,
        r#"String::from(four)"#,
        r#"String::from("4", "5")"#,
        "String::from(4)",
        r#"std::string::String::from("4")"#,
    ] {
        assert_eq!(expected_literal(operand, &plain), None, "{operand}");
    }
    let mut shadowed = RustIndex::default();
    let path = std::path::PathBuf::from("src/lib.rs");
    let facts = summarize_file(path.clone(), "pub struct String(u8);\n".to_string());
    shadowed.insert_file_only(path, facts);
    assert_eq!(expected_literal(r#"String::from("4")"#, &shadowed), None);
    assert_eq!(expected_literal("4", &shadowed).as_deref(), Some("4"));
    // A local `trait From` is refused as a precaution (unit-level only:
    // the ordinary-prelude form does not compile, E0034).
    let mut converting = RustIndex::default();
    let path = std::path::PathBuf::from("src/lib.rs");
    let facts = summarize_file(
        path.clone(),
        "trait From<T> { fn from(value: T) -> Self; }\n".to_string(),
    );
    converting.insert_file_only(path, facts);
    assert_eq!(expected_literal(r#"String::from("4")"#, &converting), None);
    assert_eq!(expected_literal("4", &converting).as_deref(), Some("4"));
}

#[test]
fn compares_only_one_by_value_type() {
    let plain = RustIndex::default();
    assert!(compares_by_value("u32", "u32", &plain));
    assert!(compares_by_value("String", "String", &plain));
    // `&str` takes Deref coercion from any `&W` with `Target = str`.
    assert!(!compares_by_value("&str", "&str", &plain));
    assert!(!compares_by_value("String", "&str", &plain));
    assert!(!compares_by_value("u32", "u64", &plain));
    assert!(!compares_by_value("Score", "Score", &plain));
    let mut shadowed = RustIndex::default();
    let path = std::path::PathBuf::from("src/lib.rs");
    let facts = summarize_file(path.clone(), "pub struct u32(u8);\n".to_string());
    shadowed.insert_file_only(path, facts);
    assert!(!compares_by_value("u32", "u32", &shadowed));
}

#[test]
fn reads_parameter_types_without_spacing() {
    assert_eq!(
        parameter_types("fn check(a: & str, b: String) { }", "check"),
        Some(vec!["&str".to_string(), "String".to_string()])
    );
}
