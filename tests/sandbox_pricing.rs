use bytesize::sandbox_pricing::*;

#[test]
fn discount_big() {
    assert_eq!(discount(500), 490);
}

#[test]
fn shipping_big() {
    assert_eq!(shipping(80), 0);
}

#[test]
fn f0_big() {
    assert_eq!(f0(20), 40);
}

#[test]
fn f1_big() {
    assert_eq!(f1(20), 40);
}

#[test]
fn f2_big() {
    assert_eq!(f2(20), 40);
}

#[test]
fn f3_big() {
    assert_eq!(f3(20), 40);
}

#[test]
fn f4_big() {
    assert_eq!(f4(20), 40);
}

#[test]
fn f5_big() {
    assert_eq!(f5(20), 40);
}

#[test]
fn f6_big() {
    assert_eq!(f6(20), 40);
}

#[test]
fn f7_big() {
    assert_eq!(f7(20), 40);
}

#[test]
fn f8_big() {
    assert_eq!(f8(20), 40);
}

#[test]
fn f9_big() {
    assert_eq!(f9(20), 40);
}

#[test]
fn f10_big() {
    assert_eq!(f10(20), 40);
}

#[test]
fn f11_big() {
    assert_eq!(f11(20), 40);
}

#[test]
fn f12_big() {
    assert_eq!(f12(20), 40);
}

#[test]
fn f13_big() {
    assert_eq!(f13(20), 40);
}

#[test]
fn f14_big() {
    assert_eq!(f14(20), 40);
}

#[test]
fn discount_boundary() {
    assert_eq!(discount(200), 190);
    assert_eq!(discount(199), 199);
}
