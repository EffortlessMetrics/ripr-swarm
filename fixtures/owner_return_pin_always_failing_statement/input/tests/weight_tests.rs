use owner_pin_control::weight;

#[test]
fn pin_then_unequal_literals() {
    assert_eq!(weight(4), 12);
    assert_eq!(1, 2);
}

#[test]
fn pin_then_assert_false() {
    assert_eq!(weight(4), 12);
    assert!(false);
}

#[test]
fn pin_then_panic() {
    assert_eq!(weight(4), 12);
    panic!("never reached by a passing run");
}

#[test]
fn unequal_literals_then_pin() {
    assert_eq!(1, 2);
    assert_eq!(weight(4), 12);
}
