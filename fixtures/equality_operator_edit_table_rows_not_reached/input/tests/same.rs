use equality_operator_edit_table_rows_not_reached_fixture::same;

#[test]
fn same_over_a_table() {
    for (left, right) in [(100, 99), (100, 100)] {
        assert_eq!(same(left, right), left == right);
    }
}
