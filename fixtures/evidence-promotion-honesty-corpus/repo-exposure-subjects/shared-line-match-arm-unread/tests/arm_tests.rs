use shared_line_arms::{nested, price, rebound, rebound_multi};

#[test]
fn a_clean_shared_line_arm() {
    assert_eq!(price(2), 20);
}

#[test]
fn a_rebound_argument() {
    assert_eq!(rebound(2), 0);
}

#[test]
fn a_rebound_argument_before_arms_on_their_own_lines() {
    assert_eq!(rebound_multi(2), 0);
}

#[test]
fn an_argument_that_misses_the_inner_match() {
    assert_eq!(nested(1, 5), 0);
}
