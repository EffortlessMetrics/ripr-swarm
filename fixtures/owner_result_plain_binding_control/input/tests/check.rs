use owner_result_plain_binding_control_fixture::tax;

#[test]
fn plain_binding_observes_the_owner_value() {
    let amount = tax(100);
    assert_eq!(amount, 90);
}
