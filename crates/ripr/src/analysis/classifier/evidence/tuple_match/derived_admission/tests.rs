#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::*;

fn iteration_is_admitted(source: &str) -> bool {
    parsed(source)
        .and_then(|root| named_function(&root, "terminalize_proof"))
        .and_then(|function| canonical_receipt_iteration(&function))
        .unwrap_or(false)
}

fn projection_is_admitted(body: &str) -> bool {
    let source = format!("#[test] fn projection() {{ {body} }}");
    parsed(&source)
        .and_then(|root| named_function(&root, "projection"))
        .and_then(|function| {
            top_level_projection_observes(&function, "terminalize_proof", "request_identity_v2")
        })
        .unwrap_or(false)
}

#[test]
fn canonical_receipts_parameter_supplies_the_iterator() {
    assert!(iteration_is_admitted(
        "fn terminalize_proof(receipts: &[Receipt]) { receipts.iter().filter_map(|receipt| Some(receipt)).collect() }"
    ));
}

#[test]
fn unrelated_receipts_cannot_supply_the_iterator() {
    assert!(!iteration_is_admitted(
        "fn terminalize_proof(receipts: &[Receipt], unrelated_receipts: &[Receipt]) { unrelated_receipts.iter().filter_map(|receipt| Some(receipt)).collect() }"
    ));
}

#[test]
fn local_or_transformed_receipts_remain_unverified() {
    for source in [
        "fn terminalize_proof(input: &[Receipt]) { let receipts = input; receipts.iter().filter_map(|receipt| Some(receipt)).collect() }",
        "fn terminalize_proof(receipts: &[Receipt]) { receipts.iter().skip(1).filter_map(|receipt| Some(receipt)).collect() }",
        "fn terminalize_proof(receipts: &[Receipt]) { receipts.iter().filter_map(adapter(|receipt| Some(receipt))).collect() }",
    ] {
        assert!(!iteration_is_admitted(source), "{source}");
    }
}

#[test]
fn assertions_after_the_unique_owner_result_are_admitted() {
    assert!(projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let terminal = terminalize_proof(&receipts);
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn identity_assertion_must_match_the_fed_receipt() {
    assert!(!projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "input-receipt".to_string() }];
            let terminal = terminalize_proof(&receipts);
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn cardinality_and_relation_without_identity_remain_unverified() {
    assert!(!projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let terminal = terminalize_proof(&receipts);
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn shadowed_owner_result_cannot_borrow_assertions() {
    for shadow in [
        r#"let terminal = [(0, "request_identity_v2")];"#,
        r#"let (terminal,) = ([(0, "request_identity_v2")],);"#,
    ] {
        let body = format!(
            r#"let receipts = vec![Receipt {{ id: "receipt-1".to_string() }}];
                let terminal = terminalize_proof(&receipts);
                {shadow}
                assert_eq!(terminal.len(), 1);
                assert_eq!(terminal[0].0.id, "receipt-1");
                assert_eq!(terminal[0].1, "request_identity_v2");"#
        );
        assert!(!projection_is_admitted(&body), "{shadow}");
    }
}

#[test]
fn mutable_receipt_binding_remains_unverified() {
    assert!(!projection_is_admitted(
        r#"let mut receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let terminal = terminalize_proof(&receipts);
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn mutable_shadow_over_the_fed_receipt_binding_remains_unverified() {
    // The owner call receives the mutable shadow, not the earlier
    // immutable initializer, so counting every binding of the name makes
    // the fed input ambiguous and the whole lookup fails closed.
    assert!(!projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let mut receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let terminal = terminalize_proof(&receipts);
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn destructuring_shadow_over_the_fed_receipt_name_is_ambiguous() {
    // A tuple destructuring re-binding of the name is still a competing
    // binding of `receipts`: the owner call would receive the destructured
    // shadow, so counting must see it and fail closed instead of
    // crediting the earlier immutable initializer.
    assert!(!projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let (receipts, other) = (vec![Receipt { id: "input-receipt".to_string() }], 1);
            let terminal = terminalize_proof(&receipts);
            assert_eq!(terminal.len(), 1);
            // The assertion must carry the earlier initializer's identity: a
            // lookup that ignores the destructuring shadow would derive
            // "receipt-1" and admit, so only the shadow count can reject.
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn shadow_after_the_owner_call_leaves_the_fed_identity_intact() {
    // Bindings declared after the owner call cannot feed it, so the
    // earlier immutable initializer stays the exact fed input; counting
    // the whole body instead would over-reject this honest shape.
    assert!(projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "receipt-1".to_string() }];
            let terminal = terminalize_proof(&receipts);
            let receipts = vec![Receipt { id: "input-receipt".to_string() }];
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");"#
    ));
}

#[test]
fn assertions_before_the_owner_call_are_not_its_observation() {
    // The complete oracle evidence is present, but every observation
    // precedes the owner call, so statement order is the only rejection
    // reason and the fed-identity requirement cannot mask it.
    assert!(!projection_is_admitted(
        r#"let receipts = vec![Receipt { id: "receipt-1".to_string() }];
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].0.id, "receipt-1");
            assert_eq!(terminal[0].1, "request_identity_v2");
            let terminal = terminalize_proof(&receipts);"#
    ));
}
