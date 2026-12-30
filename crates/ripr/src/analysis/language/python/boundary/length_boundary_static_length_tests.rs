#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::length_boundary::static_length;

#[test]
fn static_length_reads_dict_literal_keys_values_and_items() -> Result<(), String> {
    for suffix in ["keys()", "values()", "items()"] {
        let text = format!("{{\"one\": 1, \"two\": 2}}.{suffix}");
        assert_eq!(static_length(&text), Some(2), "{text}");
    }
    assert_eq!(static_length("{**base}.keys()"), None);
    assert_eq!(static_length(r#"{"a": 1, 'a': 2}.keys()"#), Some(1));
    assert_eq!(static_length("{1: 1, 1.0: 2}.keys()"), Some(1));
    assert_eq!(static_length("{1: 1, True: 2}.values()"), Some(1));
    assert_eq!(static_length(r#"{"a": 1, "\x61": 2}.keys()"#), None);
    Ok(())
}

#[test]
fn static_length_reads_unfiltered_generators_over_literal_iterables() -> Result<(), String> {
    assert_eq!(static_length("(x for x in [\"a\", \"b\", \"c\"])"), Some(3));
    assert_eq!(static_length("(item for item in (1, 2))"), Some(2));
    assert_eq!(static_length("(x for x in [1] if x > 0)"), None);
    assert_eq!(static_length("(x for x in (y for y in [1]))"), None);
    assert_eq!(static_length("(x async for x in [1, 2])"), None);
    assert_eq!(static_length("(x for f())"), None);
    Ok(())
}

#[test]
fn static_length_reads_set_and_range_iterables() -> Result<(), String> {
    assert_eq!(static_length("{1, 2, 3}"), Some(3));
    assert_eq!(static_length("{1, 1, 2}"), Some(2));
    assert_eq!(static_length("{a, b}"), None);
    assert_eq!(static_length(r#"{"a", "\x61"}"#), None);
    assert_eq!(static_length("range(5)"), Some(5));
    assert_eq!(static_length("range(2, 5)"), Some(3));
    Ok(())
}
