#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::{Neutral, neutral_match_arm};

#[test]
fn a_neutral_literal_is_read_by_value() {
    for text in ["1", "1u64", "1_u8", "1.0", "1.", "1f64", "1.0_f32", "01"] {
        assert!(Neutral::One.is_written_as(text), "one: {text}");
        assert!(!Neutral::Zero.is_written_as(text), "not zero: {text}");
    }
    for text in ["0", "0usize", "0.0", "0_f64", "00"] {
        assert!(Neutral::Zero.is_written_as(text), "zero: {text}");
        assert!(!Neutral::One.is_written_as(text), "not one: {text}");
    }
    for text in [
        "", "10", "1.5", "0.1", "-1", "1e3", "0x1", "one", "n", "$x", "1 + 0",
    ] {
        assert!(!Neutral::One.is_written_as(text), "neither: {text}");
        assert!(!Neutral::Zero.is_written_as(text), "neither: {text}");
    }
}

#[test]
fn a_variant_method_is_read_through_its_first_matching_arm() {
    let read = |arms: &str| {
        neutral_match_arm(
            &format!("pub const fn bytes(self) -> u64 {{ match self {{ {arms} }} }}"),
            "Unit",
            "Byte",
            Neutral::One,
        )
    };
    assert_eq!(read("Unit::Byte => 1, Unit::Kilo => 1000"), Some(true));
    assert_eq!(read("Self::Kilo => 1000, Self::Byte => 1"), Some(true));
    assert_eq!(read("Self::Bit | Self::Byte => 1, _ => 8"), Some(true));
    assert_eq!(read("Unit::Byte => 8, Unit::Kilo => 1"), Some(false));
    assert_eq!(read("_ => 1000, Unit::Byte => 1"), None);
    assert_eq!(read("Unit::Byte if odd() => 1, _ => 2"), None);
    assert_eq!(read("Other::Byte => 1, _ => 2"), None);
    assert_eq!(read("Unit::Kilo => 1000"), None);
}
