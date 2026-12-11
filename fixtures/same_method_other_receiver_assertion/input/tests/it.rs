use mk::{Flag, Meta};

#[test]
fn method_call() {
    let m = Meta::new(1);
    let f = Flag::new(1);
    m.discount(5);
    assert_eq!(f.discount(100), 100);
}
