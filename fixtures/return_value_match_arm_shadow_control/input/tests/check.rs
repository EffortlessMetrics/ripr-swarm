use return_value_match_arm_shadow_control_fixture::tax;

#[test]
fn arm_binding_shadows_the_owner_result() {
    let amount = tax(100);
    let reading = Some(1);
    match reading {
        Some(amount) => assert_eq!(amount, 1),
        None => panic!("no reading"),
    }
    let _ = amount;
}
