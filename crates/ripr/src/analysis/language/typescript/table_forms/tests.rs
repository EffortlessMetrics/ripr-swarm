#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::Rewritten;

#[test]
fn an_offset_is_led_back_through_both_steps() {
    // `ab[XX]cdef` became `ab[Y]cdef`, then `cd` became `Q` and `Z` was
    // put in after it.
    let first = Rewritten {
        text: "abYcdef".to_string(),
        steps: vec![vec![(2..4, 1)]],
    };
    let both = first.then(Rewritten {
        text: "abYQZef".to_string(),
        steps: vec![vec![(3..5, 1), (5..5, 1)]],
    });
    assert_eq!(both.original_offset(0, 2), Some(0));
    assert_eq!(both.original_offset(1, 1), Some(1));
    // Written by a step, or reaching into what one wrote.
    for (start, len) in [(2, 1), (1, 2), (3, 1), (4, 1), (4, 2)] {
        assert_eq!(both.original_offset(start, len), None, "{start} {len}");
    }
    assert_eq!(both.original_offset(5, 2), Some(6));
}
