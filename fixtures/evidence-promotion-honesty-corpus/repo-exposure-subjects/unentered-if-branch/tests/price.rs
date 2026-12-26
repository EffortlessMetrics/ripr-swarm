use repo_exposure_unentered_if_branch_subject::{discount, tier};

#[test]
fn small_rate_is_kept() {
    assert_eq!(discount(0.2), 0.2);
}

#[test]
fn large_amount_is_tier_three() {
    assert_eq!(tier(12), 3);
}

#[test]
fn small_amount_is_tier_one() {
    assert_eq!(tier(4), 1);
}
