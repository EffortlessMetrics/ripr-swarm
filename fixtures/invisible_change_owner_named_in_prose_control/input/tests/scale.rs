use invisible_change_owner_named_in_prose_control::scale;

#[test]
fn four_triples() {
    // scale must triple its input
    assert_eq!(scale(4), 12, "scale of four");
}
