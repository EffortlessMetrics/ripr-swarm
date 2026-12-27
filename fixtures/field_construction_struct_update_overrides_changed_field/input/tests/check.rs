use field_construction_struct_update_overrides_changed_field_fixture::{Point, origin_shift};

#[test]
fn closure_reads_field_of_struct_update() {
    let p = origin_shift(3);
    assert_eq!((|p: Point| p.lift)(Point { lift: 1, ..p }), 1);
}

#[test]
fn field_read_of_struct_update() {
    let p = origin_shift(3);
    assert_eq!(Point { lift: 1, ..p }.lift, 1);
}
