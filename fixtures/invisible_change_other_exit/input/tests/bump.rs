use invisible_change_other_exit::bump;

#[test]
fn bump_reads_small_inputs() {
    assert_eq!(bump(200), None);
    assert_eq!(bump(0), Some(0));
}
