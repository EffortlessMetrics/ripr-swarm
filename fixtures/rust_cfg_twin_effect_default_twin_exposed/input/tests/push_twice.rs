use cfg_twin_effect::push_twice;

#[test]
fn pushes_the_value_twice() {
    let mut values = Vec::new();
    push_twice(&mut values, 4);
    assert_eq!(values, vec![4, 4]);
}
