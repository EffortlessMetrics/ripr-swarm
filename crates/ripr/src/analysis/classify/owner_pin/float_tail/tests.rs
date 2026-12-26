#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::{ArmFloatChange, FloatTailChange, FloatWidth, exit_text, float_literal_value};

#[test]
fn reads_float_literal_spellings_by_value() {
    let at64 = |text| float_literal_value(text, FloatWidth::F64);
    assert_eq!(at64("100.5"), Some(100.5));
    assert_eq!(at64("100.50"), Some(100.5));
    assert_eq!(at64("1_00.5_f64"), Some(100.5));
    assert_eq!(at64("1.005e2"), Some(100.5));
    assert_eq!(at64("100f64"), Some(100.0));
    assert_eq!(at64("-7.25"), Some(-7.25));
    assert_eq!(at64("100"), None);
    assert_eq!(at64("100.5f32"), None);
    assert_eq!(at64("x.5"), None);
    assert_eq!(at64("1.5 + 1.0"), None);
    assert_eq!(at64("100."), None);
    assert_eq!(at64("1e999"), None);
    let at32 = |text| float_literal_value(text, FloatWidth::F32);
    assert_eq!(at32("100.1"), Some(f64::from(100.1_f32)));
    assert_eq!(at32("100.1f32"), at32("100.1"));
    assert_eq!(at32("100.1f64"), None);
}

#[test]
fn reads_the_exit_value_text() {
    assert_eq!(exit_text("    100.5"), "100.5");
    assert_eq!(exit_text("    return 100.5;"), "100.5");
    assert_eq!(exit_text("return -7.0 ;"), "-7.0");
}

#[test]
fn an_arm_pin_is_blind_only_for_a_bare_owner_call_against_neither_float() {
    let change = ArmFloatChange {
        owner: "rate".to_string(),
        tail: FloatTailChange {
            before: 100.0,
            after: 100.5,
            width: FloatWidth::F64,
        },
    };
    for blind in [
        "assert_eq!(rate(0), 7.25);",
        "assert_eq!(7.25, rate(0))",
        "debug_assert_eq!(rate(0), 7.25);",
        "assert_eq!(rate(0), 7.25, \"rate {}\", 1);",
    ] {
        assert!(change.pin_cannot_notice(blind), "{blind}");
    }
    for kept in [
        // A pin of either version's value notices the change.
        "assert_eq!(rate(0), 100.5);",
        "assert_eq!(rate(0), 100.0);",
        "assert_eq!(rate(0), 1.005e2);",
        // The owner's result is transformed, or another function is called.
        "assert_eq!(rate(0) * 2.0, 7.25);",
        "assert_eq!(scale(rate(0)), 7.25);",
        "assert_eq!(other_rate(0), 7.25);",
        "assert_eq!(x * y.rate(0), 7.25);",
        // A path or receiver may name another function of that name.
        "assert_eq!(dbl::rate(0), 7.25);",
        "assert_eq!(table.rate(0), 7.25);",
        // Not an equality pin, or not a float literal.
        "assert_ne!(rate(0), 7.25);",
        "assert!(rate(0) > 7.25);",
        "assert_eq!(rate(0), EXPECTED);",
        "assert_eq!(rate(0), 7);",
    ] {
        assert!(!change.pin_cannot_notice(kept), "{kept}");
    }
}

#[test]
fn reads_only_attributes_that_rewrite_no_body_as_inert() {
    use super::attributes_inert;
    assert!(attributes_inert(
        "#[inline]\n#[must_use = \"x\"]\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n#![warn(missing_docs)]\n#[derive(Clone)]\nstruct S;"
    ));
    // A comment or string that spells an attribute is not one.
    assert!(attributes_inert(
        "// #[scale::double]\nlet s = \"#[double]\";"
    ));
    for rewriting in [
        "#[scale::double]\npub mod m {}",
        "#[double]\nfn rate() -> f64 { 1.0 }",
        "#[cfg_attr(test, double)]\nfn rate() -> f64 { 1.0 }",
        "#[ inline ] #[tokio::main]",
        "# [double]",
        "#![double]",
        "#[inline] #[double]",
    ] {
        assert!(!attributes_inert(rewriting), "{rewriting}");
    }
}
