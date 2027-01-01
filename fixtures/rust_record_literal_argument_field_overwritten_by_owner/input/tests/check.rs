use rust_record_literal_argument_field_overwritten_by_owner_fixture::{P, adult};

#[test]
fn the_owner_overwrites_the_boundary_field() {
    assert!(adult(&mut P { age: 18, score: 7 }));
}
