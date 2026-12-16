use field_construction_struct_update_closure_reads_owner_control_fixture::{Point, origin_shift};

#[test]
fn closure_reads_field_of_owner_value() {
    let p = origin_shift(3);
    assert_eq!((|p: Point| p.lift)(p), 1);
}
