#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::nested_record_read"))]
use super::*;

const FIELD_BEFORE: &str = "inner: Inner { width: dx, lift: 0 },";
const FIELD_AFTER: &str = "inner: Inner { width: dx, lift: 1 },";

fn field_nested(before: Option<&str>) -> Vec<NestedRecordField> {
    nested_fields_of(&ProbeFamily::FieldConstruction, before, FIELD_AFTER)
}

#[test]
fn field_construction_names_the_changed_sub_field_and_the_unchanged_tokens() {
    let nested = field_nested(Some(FIELD_BEFORE));
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].field, "inner");
    assert_eq!(nested[0].changed, vec!["lift".to_string()]);
    assert_eq!(
        nested[0].past_tokens,
        vec!["inner".to_string(), "width".to_string()]
    );
}

#[test]
fn return_value_names_only_changed_nested_fields() {
    let nested = nested_fields_of(
        &ProbeFamily::ReturnValue,
        Some("Outer { inner: Inner { width: dx, lift: 0 }, label: Tag { name: n } }"),
        "Outer { inner: Inner { width: dx, lift: 1 }, label: Tag { name: n } }",
    );
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].field, "inner");
    assert_eq!(nested[0].changed, vec!["lift".to_string()]);
}

#[test]
fn a_plain_initializer_or_other_family_names_nothing() {
    assert!(
        nested_fields_of(
            &ProbeFamily::FieldConstruction,
            Some("lift: 0,"),
            "lift: 1,"
        )
        .is_empty()
    );
    assert!(nested_fields_of(&ProbeFamily::Predicate, Some(FIELD_BEFORE), FIELD_AFTER).is_empty());
}

#[test]
fn an_unknown_old_text_treats_every_sub_field_read_as_past() {
    let nested = field_nested(None);
    assert!(nested[0].changed.is_empty());
    assert!(reads_only_past("assert_eq!(p.inner.lift, 1);", &nested[0]));
}

#[test]
fn only_reads_past_to_unchanged_sub_fields_narrow() {
    let nested = field_nested(Some(FIELD_BEFORE)).remove(0);
    // Past reads of an unchanged sub-field.
    assert!(reads_only_past("assert_eq!(p.inner.width, 3);", &nested));
    assert!(reads_only_past(
        "assert_eq!(p.inner.x, 3, \"inner lift\");",
        &nested
    ));
    assert!(reads_only_past(
        "assert_eq!((p.inner.width, q.inner.width), (3, 3));",
        &nested
    ));
    // The changed sub-field, the whole field, a method call, a bare binding.
    assert!(!reads_only_past("assert_eq!(p.inner.lift, 1);", &nested));
    assert!(!reads_only_past(
        "assert_eq!((p.inner.width, p.inner.lift), (3, 1));",
        &nested
    ));
    assert!(!reads_only_past(
        "assert_eq!(p.inner, Inner { width: 3, lift: 1 });",
        &nested
    ));
    assert!(!reads_only_past("assert!(p.inner.is_lifted());", &nested));
    assert!(!reads_only_past(
        "assert_eq!((p.inner.width, inner), (3, x));",
        &nested
    ));
    // No mention, or an assertion form ripr does not read.
    assert!(!reads_only_past("assert_eq!(p.k, 2);", &nested));
    assert!(!reads_only_past("check!(p.inner.width);", &nested));
}
