use mk::Meta;

#[test]
fn method_call() {
    let m = Meta::new(1);
    assert_eq!(m.discount(100), 90);
}
