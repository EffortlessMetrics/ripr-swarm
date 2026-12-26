#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::args;
use super::assistant_loop;

#[test]
fn assistant_loop_dispatch_wiring_help_exits_cleanly() {
    assert_eq!(assistant_loop(&args(&["--help"])), Ok(()));
    assert_eq!(assistant_loop(&args(&[])), Ok(()));
}
