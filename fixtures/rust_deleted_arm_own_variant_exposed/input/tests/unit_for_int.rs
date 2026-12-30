use rust_deleted_arm_own_variant_exposed_fixture::{Unit, by_int};

#[test]
fn pins_the_byte_unit() {
    assert_eq!(by_int(1), Unit::Byte);
}
