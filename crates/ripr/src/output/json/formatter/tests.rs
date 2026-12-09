#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::{array_field, escape, field, float_field, number_field};

#[test]
fn confidence_basis_fields_write_nothing_when_empty() {
    let mut out = String::new();
    super::confidence_basis_fields(&mut out, 1, &[], Some("ignored"));
    assert!(out.is_empty());
}

#[test]
fn confidence_basis_fields_render_valid_escaped_json() -> Result<(), String> {
    let entries = vec![
        crate::domain::ConfidenceBasisEntry {
            code: "a",
            summary: "say \"hi\"\n".to_string(),
        },
        crate::domain::ConfidenceBasisEntry {
            code: "b",
            summary: "two".to_string(),
        },
    ];
    let mut out = String::from("{\n");
    super::confidence_basis_fields(&mut out, 1, &entries, Some("why \\ line"));
    out.push_str("  \"next\": 1\n}");
    let value: serde_json::Value = serde_json::from_str(&out).map_err(|e| format!("{e}: {out}"))?;
    assert_eq!(value["confidence_basis"][0]["summary"], "say \"hi\"\n");
    assert_eq!(value["confidence_basis"][1]["code"], "b");
    assert_eq!(value["confidence_why_capped"], "why \\ line");
    Ok(())
}

#[test]
fn escapes_json() {
    assert_eq!(escape("a\"b\n"), "a\\\"b\\n");
}

#[test]
fn escapes_backslash_and_control_chars() {
    assert_eq!(escape("\\\u{0008}\t"), "\\\\\\u0008\\t");
}

#[test]
fn escape_into_appends_without_disturbing_the_buffer() {
    use super::escape_into;
    let mut out = String::from("{\"a\": \"");
    escape_into(&mut out, "x\"y\n\\");
    out.push('"');
    assert_eq!(out, "{\"a\": \"x\\\"y\\n\\\\\"");
    // Delegation keeps the allocating spelling identical.
    assert_eq!(escape("x\"y\n\\"), "x\\\"y\\n\\\\");
}

#[test]
fn renders_scalar_fields() {
    let mut out = String::new();

    field(&mut out, 1, "name", "a\"b", true);
    number_field(&mut out, 1, "count", 7, true);
    float_field(&mut out, 1, "score", 0.125, false);

    assert_eq!(
        out,
        "  \"name\": \"a\\\"b\",\n  \"count\": 7,\n  \"score\": 0.12\n"
    );
}

#[test]
fn renders_array_fields_with_and_without_values() {
    let mut out = String::new();

    array_field(
        &mut out,
        1,
        "stop_reasons",
        &["a\"b".to_string(), "c".to_string()],
        true,
    );
    array_field(&mut out, 1, "missing", &[], false);

    assert_eq!(
        out,
        "  \"stop_reasons\": [\"a\\\"b\", \"c\"],\n  \"missing\": []\n"
    );
}
