use invisible_change_other_exit_control::bump;

#[test]
fn bump_reads_small_inputs() {
    assert_eq!(bump(200), None);
    assert_eq!(bump(2), Some(6));
}
