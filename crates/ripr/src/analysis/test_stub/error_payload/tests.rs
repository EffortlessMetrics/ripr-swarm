#![cfg(not(ripr_lib_test_skip = "analysis::test_stub"))]
use super::{Payload, payload};

fn tuple(values: &[&str]) -> Option<Payload> {
    Some(Payload::Tuple(
        values.iter().map(|value| value.to_string()).collect(),
    ))
}

#[test]
fn a_returned_error_gives_its_payload() {
    for expression in [
        "Err(E::Mismatch(b.into(), a.into()))",
        "return Err(E::Mismatch(b.into(), a.into()));",
        "return Err(E::Mismatch(\n    b.into(),\n    a.into(),\n))",
    ] {
        assert_eq!(
            payload(expression, "E::Mismatch"),
            tuple(&["b.into()", "a.into()"]),
            "{expression}"
        );
    }
    assert_eq!(
        payload("Err(E::Bad { at: i + 1, c })", "E::Bad"),
        Some(Payload::Record(vec![
            ("at".to_string(), "i + 1".to_string()),
            ("c".to_string(), "c".to_string()),
        ]))
    );
}

#[test]
fn a_variant_without_values_has_no_payload() {
    for expression in ["Err(E::Bad)", "read(x).map_err(E::Bad)", "Err(E::Other(1))"] {
        assert_eq!(payload(expression, "E::Bad"), None, "{expression}");
    }
    assert_eq!(
        payload("if a { Err(E::Bad(1)) } else { Err(E::Bad(2)) }", "E::Bad"),
        None
    );
}

#[test]
fn a_value_the_test_cannot_restate_is_partial() {
    for (expression, text) in [
        ("find(x).ok_or(E::Bad(x))", "E::Bad(x)"),
        ("Err(E::Bad(x))?", "E::Bad(x)"),
        ("Err(E::Bad { at: 1, ..base })", "E::Bad { at: 1, ..base }"),
    ] {
        assert_eq!(
            payload(expression, "E::Bad"),
            Some(Payload::Partial(text.to_string())),
            "{expression}"
        );
    }
}
