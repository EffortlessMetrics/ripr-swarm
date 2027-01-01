use ids::Ids;

#[test]
fn numbers_start_at_the_first() {
    let ids = Ids::starting_at(7);
    assert_eq!(ids.next_id(), 7);
    assert_eq!(ids.next_id(), 8);
}
