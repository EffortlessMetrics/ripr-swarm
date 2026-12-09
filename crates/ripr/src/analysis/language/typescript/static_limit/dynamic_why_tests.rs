#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::{container_holds_identifier, dynamic_assertion_why};

#[test]
fn expected_value_shapes_get_distinct_reasons() {
    let undefined = dynamic_assertion_why("is", Some("undefined"));
    assert!(undefined.contains("expects `undefined`"), "{undefined}");
    let members = dynamic_assertion_why("toEqual", Some("{ items: [item1, item2] }"));
    assert!(members.contains("contains variables"), "{members}");
    let variable = dynamic_assertion_why("toBe", Some("expectedTotal"));
    assert!(
        variable.contains("non-literal dynamic argument"),
        "{variable}"
    );
    let missing = dynamic_assertion_why("toBe", None);
    assert!(
        missing.contains("non-literal dynamic argument"),
        "{missing}"
    );
}

#[test]
fn container_scan_ignores_keys_strings_and_keyword_literals() {
    assert!(!container_holds_identifier(
        "{ a: 'x y', b: [1, 2.5e3], c: null }"
    ));
    assert!(!container_holds_identifier(
        "[true, false, undefined, 'item1']"
    ));
    assert!(container_holds_identifier("{ items: [item1, item2] }"));
    assert!(container_holds_identifier("[1, item]"));
    assert!(container_holds_identifier("{ item }"));
    assert!(container_holds_identifier("{ ...base, n: 1 }"));
    assert!(!container_holds_identifier("foo"));
    // Not variables: calls, member reads, `new`, asymmetric matchers and
    // the non-finite number globals keep the generic wording.
    assert!(!container_holds_identifier("[1, f(2)]"));
    assert!(!container_holds_identifier("{ id: expect.any(String) }"));
    assert!(!container_holds_identifier("{ n: NaN, m: [Infinity] }"));
    assert!(!container_holds_identifier("{ d: new Date(0) }"));
    assert!(!container_holds_identifier("[Number.MAX_VALUE]"));
    // Computed keys, member reads by index and call arguments are not
    // member values either.
    assert!(!container_holds_identifier("{ [key]: 1 }"));
    assert!(!container_holds_identifier("[obj[key]]"));
    assert!(!container_holds_identifier("[f(1, value, 3)]"));
    assert!(container_holds_identifier("{ a: [1, { b: item }] }"));
    assert!(container_holds_identifier("[[item]]"));
}
