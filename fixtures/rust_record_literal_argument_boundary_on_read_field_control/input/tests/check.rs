use rust_record_literal_argument_boundary_on_read_field_control_fixture::{P, adult};

#[test]
fn boundary_value_sits_on_the_field_the_owner_reads() {
    assert_eq!(adult(&P { age: 18, score: 7 }), true);
}
