#[test]
fn method_call() {
    let m = mk::Meta::new(1);
    let _ = m.discount(100);
    assert_eq!(mk::Flag::new(1).discount(100), 100);
}
