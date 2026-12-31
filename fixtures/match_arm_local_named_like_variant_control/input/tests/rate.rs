#![allow(non_snake_case, unused_mut)]
use match_arm_local_named_like_variant_control_fixture::{Tone, rate};

#[test]
fn beta_has_its_rate() {
    let mut Alpha = Tone::Beta;
    let got = rate(Alpha);
    assert_eq!(got, 7);
}
