use repo_exposure_early_return_taken_subject::{level, tier};

#[test]
fn large_amount_is_tier_three() {
    assert_eq!(tier(12), 3);
}

#[test]
fn large_amount_is_level_three() {
    assert_eq!(level(12), 3);
}

#[test]
fn small_amount_is_level_one() {
    assert_eq!(level(4), 7);
}
