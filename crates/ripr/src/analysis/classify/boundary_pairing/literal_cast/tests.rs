use super::is_exact_literal_cast;

#[test]
fn a_literal_the_target_type_keeps_is_exact() {
    for argument in [
        "10u8 as u32",
        "10 as u32",
        "(10u8) as u64",
        "0xFFu8 as u32",
        "255u8 as u8",
        "-1i64 as i64",
        "-128i32 as i8",
        "-0i32 as u32",
        "1_000u32 as u128",
    ] {
        assert!(is_exact_literal_cast(argument), "{argument}");
    }
}

#[test]
fn a_cast_that_wraps_truncates_or_is_unread_is_not_exact() {
    for argument in [
        "-1i64 as u32",
        "-1 as u32",
        "300u16 as u8",
        "128u8 as i8",
        "-129i32 as i8",
        "x as u32",
        "10.0 as u32",
        "10u8 as u32 as u64",
        "10u8 as usize",
        "10u8 as f64",
        "f(10u8) as u32",
        "10u8",
    ] {
        assert!(!is_exact_literal_cast(argument), "{argument}");
    }
}
