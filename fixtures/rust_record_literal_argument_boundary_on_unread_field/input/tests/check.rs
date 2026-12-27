use rust_record_literal_argument_boundary_on_unread_field_fixture::{P, adult};

#[test]
fn boundary_value_sits_on_a_field_the_owner_does_not_read() {
    assert_eq!(adult(&P { age: 40, score: 18 }), true);
}
