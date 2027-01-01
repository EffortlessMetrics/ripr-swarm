#![cfg(not(ripr_lib_test_skip = "analysis::classify::text"))]
use super::*;

#[test]
fn constructor_payloads_read_literals_inside_matching_constructor_only() -> Result<(), String> {
    let payloads = error_constructor_payloads(
        r#"assert_eq!(err, CargoAllowError::new(format!("duplicate allow id `{}`", id)), "message outside");"#,
    );
    if payloads.len() != 1 {
        return Err(format!(
            "expected one constructor payload, got {payloads:?}"
        ));
    }
    let payload = &payloads[0];
    if payload.path != "CargoAllowError::new" {
        return Err(format!("unexpected constructor path: {}", payload.path));
    }
    if payload.string_literals != vec!["duplicate allow id `{}`".to_string()] {
        return Err(format!(
            "unexpected constructor literals: {:?}",
            payload.string_literals
        ));
    }
    Ok(())
}

#[test]
fn constructor_payloads_keep_the_literal_after_punctuation() {
    for prefix in [
        "','",
        "b')'",
        r#"'"'"#,
        "/* , */ 1",
        "/* outer /* ) */ ) */ 1",
        "1 // ) ,\n",
        "value as &'static str",
    ] {
        let text = format!(r###"Err(Fault::Bad({prefix}, r##"λ"#, ) ["##, "tail")), "outside""###);
        let expected = vec!["tail".to_string(), "λ\"#, ) [".to_string()];
        assert_eq!(
            error_constructor_payloads(&text),
            [ErrorConstructorPayload {
                path: "Fault::Bad".to_string(),
                string_literals: expected.clone(),
            }],
            "{text}"
        );
        assert_eq!(
            error_result_payload_literal_sets(&text),
            [expected],
            "{text}"
        );
    }
}

#[test]
fn text_inside_a_raw_string_or_nested_comment_is_not_a_constructor() {
    for text in [
        r##"r#"a" Err(Fault::Bad("fake")) "b"#"##,
        r#"/* outer /* nested */ Err(Fault::Bad("fake")) */"#,
        r#"Err(Fault::Bad(')', "unfinished""#,
    ] {
        assert!(error_constructor_payloads(text).is_empty(), "{text}");
        assert!(error_result_payload_literal_sets(text).is_empty(), "{text}");
    }
    let text = r##"Err(Fault::Bad(',', /* outer /* x */ "fake" */ r#"a,b"#))"##;
    assert_eq!(error_result_payload_literal_sets(text), [vec!["a,b"]]);
}

#[test]
fn constructor_payloads_ignore_comments() -> Result<(), String> {
    let payloads = error_constructor_payloads(
        r#"assert_eq!(err, CargoAllowError::new("real" /* "block comment" */)); // OtherError::new("line comment")"#,
    );
    if payloads.len() != 1 {
        return Err(format!(
            "comments should not add constructor calls: {payloads:?}"
        ));
    }
    if payloads[0].string_literals != vec!["real".to_string()] {
        return Err(format!(
            "comments should not add string literals: {:?}",
            payloads[0].string_literals
        ));
    }
    Ok(())
}

#[test]
fn tuple_like_enum_variant_constructors_carry_payloads() -> Result<(), String> {
    // #3232: `MyError::Io("network")` is an idiomatic tuple-variant error
    // constructor and must reach the constructor-payload evidence path.
    let payloads = error_constructor_payloads(
        r#"assert_eq!(err, LedgerError::InsufficientFunds("account 42"));"#,
    );
    if payloads.len() != 1 {
        return Err(format!(
            "expected one tuple-variant payload, got {payloads:?}"
        ));
    }
    if payloads[0].path != "LedgerError::InsufficientFunds" {
        return Err(format!("unexpected path: {}", payloads[0].path));
    }
    if payloads[0].string_literals != vec!["account 42".to_string()] {
        return Err(format!(
            "unexpected literals: {:?}",
            payloads[0].string_literals
        ));
    }
    Ok(())
}

#[test]
fn non_call_associated_paths_are_not_promoted_by_case() -> Result<(), String> {
    // #3232: the constructor gate only sees paths immediately followed by
    // a call `(`. Bare associated constants and brace-initialised struct
    // variants must not become payload evidence merely because a segment
    // is uppercase; struct variants are outside this extractor's syntax
    // boundary (documented on `is_error_constructor_path`).
    let payloads = error_constructor_payloads(
        r#"let level = LogLevel::MAX; make(LogError::InvalidState { code: 7 });"#,
    );
    if !payloads.is_empty() {
        return Err(format!(
            "non-call/brace-initialised paths must not carry payloads: {payloads:?}"
        ));
    }
    Ok(())
}

#[test]
fn result_error_payload_literals_read_err_arguments_only() -> Result<(), String> {
    let payloads = error_result_payload_literal_sets(
        r#"assert_eq!(validate(), Err("$.mode did not match".to_string()), "outside message");"#,
    );
    if payloads != vec![vec!["$.mode did not match".to_string()]] {
        return Err(format!("unexpected payloads: {payloads:?}"));
    }
    Ok(())
}

#[test]
fn result_error_payload_literals_ignore_comments_and_strings() -> Result<(), String> {
    let payloads = error_result_payload_literal_sets(
        r#"
// Err("comment")
/* Err("block comment") */
let text = "Err(\"string literal\")";
return Err(format!("{path} schema uses non-local ref {reference}"));
"#,
    );
    if payloads
        != vec![vec![
            "{path} schema uses non-local ref {reference}".to_string(),
        ]]
    {
        return Err(format!("unexpected payloads: {payloads:?}"));
    }
    Ok(())
}

#[test]
fn result_error_payload_numeric_literals_read_assertion_text() -> Result<(), String> {
    let payloads = error_result_payload_numeric_literals("assert_eq!(next(7), Err(404));");
    if payloads != vec!["404".to_string()] {
        return Err(format!("unexpected numeric payloads: {payloads:?}"));
    }
    let suffixed = error_result_payload_numeric_literals("assert_eq!(step(3), Err(9u8));");
    if suffixed != vec!["9u8".to_string()] {
        return Err(format!("unexpected suffixed payloads: {suffixed:?}"));
    }
    let variants = error_result_payload_numeric_literals("assert_eq!(check(30), Err(E::Heavy));");
    if !variants.is_empty() {
        return Err(format!(
            "enum variants must not read as numeric: {variants:?}"
        ));
    }
    if !numeric_err_literals_equal("404", "404u16") {
        return Err("suffix spelling must not change the compared value".to_string());
    }
    if !numeric_err_literals_equal("0x194", "404") {
        return Err("hex and decimal must compare equal when values match".to_string());
    }
    if !numeric_err_literals_equal("0b110010100", "404") {
        return Err("binary and decimal must compare equal when values match".to_string());
    }
    if numeric_err_literals_equal("404", "405") {
        return Err("different values must not compare equal".to_string());
    }
    if numeric_err_literals_differ("404", "0b110010100") {
        return Err("equal radix spellings must not count as different".to_string());
    }
    if !numeric_err_literals_differ("404", "405") {
        return Err("provably different values must differ".to_string());
    }
    if numeric_err_literals_differ("404", "b'A'") {
        return Err("unparsed byte literals must fail closed on inequality".to_string());
    }
    if numeric_err_literals_equal("0x1f32", "0x1") {
        return Err("a hexadecimal number has no float suffix".to_string());
    }
    if numeric_err_literals_differ("-0", "0") {
        return Err("minus zero is zero".to_string());
    }
    Ok(())
}
