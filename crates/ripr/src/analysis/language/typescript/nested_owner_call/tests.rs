#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

#[test]
fn nested_owner_packet_evaluates_computed_class_keys() {
    for observed in [
        "discount(class { [discount(50)] = 0 })",
        "discount(class { [discount(50)]() {} })",
        "discount(class { accessor [discount(50)] = 0 })",
    ] {
        assert_eq!(
            nested_owner_call(observed, NestedOwnerIdentity::Selected(&["discount"])),
            Ok(Some("discount".to_string())),
            "{observed}"
        );
    }
}
