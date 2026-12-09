#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "config"))]
use super::*;

#[test]
fn inventory_lists_every_admitted_source_class_once() {
    let mut seen = std::collections::BTreeSet::new();
    for row in VERIFICATION_SOURCE_INVENTORY {
        assert!(
            seen.insert(row.class),
            "duplicate inventory row for {:?}",
            row.class
        );
        assert!(!row.owner.is_empty());
        assert!(!row.domains.is_empty());
    }
    assert_eq!(
        seen.len(),
        VerificationContractSourceClass::ALL.len(),
        "inventory must cover every closed source class"
    );
}
