#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;

#[test]
fn char_and_byte_literals_are_boundaries_but_lifetimes_and_strings_are_not() {
    // semver's `digit < b'0' || digit > b'9'`: the mask hides char
    // literals, so without reading them back the boundary vanished.
    assert_eq!(
        extract_literals("digit < b'0' || digit > b'9'"),
        vec!["b'0'".to_string(), "b'9'".to_string()]
    );
    assert_eq!(extract_literals("c == 'x'"), vec!["'x'".to_string()]);
    assert_eq!(extract_literals("c == '\\n'"), vec!["'\\n'".to_string()]);
    assert_eq!(
        extract_literals("c == 'é' || c == '→'"),
        vec!["'é'".to_string(), "'→'".to_string()]
    );
    // A `b` that ends an identifier is not a byte prefix.
    assert_eq!(extract_literals("verb'x'"), vec!["'x'".to_string()]);
    for text in [
        "fn f<'a>(x: &'a str) -> &'a str { x }",
        "'outer: loop { break 'outer; }",
        "let s = \"b'9'\"; // b'8'",
    ] {
        assert!(extract_literals(text).is_empty(), "{text}");
    }
    let facts = extract_literal_facts("let a = 1;\nlet c = b'z';", 10);
    assert!(
        facts
            .iter()
            .any(|fact| fact.line == 11 && fact.value == "b'z'"),
        "{facts:?}"
    );
}

#[test]
fn extract_literals_sorts_and_deduplicates_values() {
    let values = extract_literals("let a = 42;\nlet b = -7;\nlet c = 42;");

    assert_eq!(values, vec!["-7".to_string(), "42".to_string()]);
}

#[test]
fn extract_literal_facts_preserves_source_lines_and_ignores_bare_minus() {
    let facts = extract_literal_facts("let a = -;\nlet b = -12;\nlet c = 3 + 3;", 40);

    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0].line, 41);
    assert_eq!(facts[0].value, "-12");
    assert_eq!(facts[1].line, 42);
    assert_eq!(facts[1].value, "3");
}

#[test]
fn extract_literal_facts_deduplicates_same_value_on_same_line_only() {
    let facts = extract_literal_facts("let a = 9 + 9;\nlet b = 9;", 1);

    let values_by_line = facts
        .iter()
        .map(|fact| (fact.line, fact.value.as_str()))
        .collect::<Vec<_>>();

    assert_eq!(values_by_line, vec![(1, "9"), (2, "9")]);
}

#[test]
fn extract_literals_ignores_malformed_radix_prefix_without_digits() {
    let values = extract_literals("let bad = 0b_cnt + 0x_ + 0o_mode;");

    assert!(values.is_empty());
}

#[test]
fn extract_literals_handles_radix_prefixes_suffixes_and_case() {
    let values = extract_literals("let flags = 0B1010usize + 0O77_u8 + 0Xff_i32 + 0b_1010_u16;");

    assert_eq!(values, vec!["0b1010", "0o77", "0xff"]);
}

#[test]
fn extract_literals_handles_decimal_float_exponents_and_suffixes() {
    let values = extract_literals("let ratio = 1_000.50f64 + 2e+3_f32 + 4E-2 + 9e_name;");

    assert_eq!(values, vec!["1000.50", "2e+3", "4e-2", "9"]);
}

#[test]
fn extract_literals_respects_identifier_and_unary_boundaries() {
    let values =
        extract_literals("let value9 = total - discount + foo_42 + (-7) + [ -8, amount*-9 ];");

    assert_eq!(values, vec!["-7", "-8", "-9"]);
}

#[test]
fn extract_literals_ignores_invalid_radix_without_later_digit_leakage() {
    let values = extract_literals("let bad = 0b_2 + 0x_g1 + 0o_8;");

    assert!(values.is_empty());
}
