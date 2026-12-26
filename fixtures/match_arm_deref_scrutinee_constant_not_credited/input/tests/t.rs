use match_arm_deref_scrutinee_constant_not_credited::{pick, Kind};

#[allow(non_upper_case_globals)]
const Beta: Kind = Kind::Alpha;

#[test]
fn picks_alpha() {
    assert_eq!(pick(&Beta), 1);
}
