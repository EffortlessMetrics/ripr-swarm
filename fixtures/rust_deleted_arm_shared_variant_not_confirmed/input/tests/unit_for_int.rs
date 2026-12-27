use rust_deleted_arm_shared_variant_not_confirmed_fixture::{Unit, by_int};

#[test]
fn pins_the_byte_unit() {
    assert_eq!(by_int(2), Unit::Byte);
}
