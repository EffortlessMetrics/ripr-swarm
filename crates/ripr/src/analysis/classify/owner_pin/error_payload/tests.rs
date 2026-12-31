#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::{ErrorPayload, error_payload, payload_kind, unwrapped_text_err_call};

#[test]
fn a_returned_error_is_read_by_what_builds_it() {
    for (statement, kind) in [
        ("return Err(1);", Some(ErrorPayload::Scalar)),
        ("Err(true)", Some(ErrorPayload::Scalar)),
        (r#"return Err("a");"#, Some(ErrorPayload::Text)),
        (r#"return Err("a".to_string());"#, Some(ErrorPayload::Text)),
        (
            r#"return Err(String::from("a"));"#,
            Some(ErrorPayload::Text),
        ),
        (
            r#"return Err(format!("a {n}"));"#,
            Some(ErrorPayload::Format),
        ),
        // `into` may build any type, and the others are not one whole error.
        (r#"return Err("a".into());"#, None),
        (r#"return Err(format!("a {n}").into());"#, None),
        ("return Err(code);", None),
        ("return Err(E::A);", None),
        ("return Err(1).or(other);", None),
        ("return Ok(1);", None),
    ] {
        assert_eq!(
            error_payload(statement).and_then(payload_kind),
            kind,
            "{statement}"
        );
    }
}

#[test]
fn a_text_error_reads_through_its_unchanged_forms() {
    for (operand, call) in [
        ("f(1).unwrap_err()", Some("f(1)")),
        ("f(1).unwrap_err().to_string()", Some("f(1)")),
        (r#"f(1).expect_err("over").as_str()"#, Some("f(1)")),
        ("f(1).unwrap_err().len()", None),
        ("f(1).to_string()", None),
    ] {
        assert_eq!(unwrapped_text_err_call(operand), call, "{operand}");
    }
}
