use literal_row_nested_unrelated_item::*;

#[test]
fn rows_reach_the_owner() {
    for (q, e) in [(10, true), (9, false)] {
        const K: u32 = 1;
        assert_eq!(over(q), e);
    }
}
