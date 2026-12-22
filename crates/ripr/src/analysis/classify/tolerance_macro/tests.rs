#![cfg(not(ripr_lib_test_skip = "analysis::classify::tolerance_macro"))]
use super::*;

fn float(text: &str) -> ToleranceOperand {
    match text.strip_prefix('-') {
        Some(rest) => ToleranceOperand::Float {
            negative: true,
            text: rest.to_string(),
        },
        None => ToleranceOperand::Float {
            negative: false,
            text: text.to_string(),
        },
    }
}

fn call(operands: [ToleranceOperand; 2], delta: &str, first_minus_second: bool) -> ToleranceCall {
    ToleranceCall {
        macro_name: "assert_delta".to_string(),
        function: "t".to_string(),
        line: 1,
        text: String::new(),
        operands,
        first_minus_second,
        delta: delta.to_string(),
    }
}

fn other() -> ToleranceOperand {
    ToleranceOperand::Other("f(\"\", \"\")".to_string())
}

/// `separates` for `assert_delta!(pin, owner(..), delta)`.
fn pinned_first(pin: &str, delta: &str, before: f64, after: f64) -> Option<bool> {
    let call = call([float(pin), other()], delta, true);
    ToleranceReading::of(&call).map(|reading| reading.separates(before, after))
}

#[test]
fn the_strsim_row_separates_in_both_directions() {
    // 1.0 -> 0.0 pinned at the old value, the new value and near either.
    assert_eq!(pinned_first("1.0", "1e-5", 1.0, 0.0), Some(true));
    assert_eq!(pinned_first("0.0", "1e-5", 1.0, 0.0), Some(true));
    assert_eq!(pinned_first("1.000001", "1e-5", 1.0, 0.0), Some(true));
    assert_eq!(pinned_first("0.000001", "1e-5", 1.0, 0.0), Some(true));
    assert_eq!(pinned_first("-0.000001", "1e-5", 1.0, 0.0), Some(true));
}

#[test]
fn a_check_that_passes_or_fails_on_both_versions_separates_nothing() {
    // A delta wide enough to accept both.
    assert_eq!(pinned_first("1.0", "2.0", 1.0, 0.0), Some(false));
    assert_eq!(pinned_first("0.5", "0.5", 1.0, 0.0), Some(false));
    // A pin neither version is near.
    assert_eq!(pinned_first("0.5", "1e-5", 1.0, 0.0), Some(false));
    assert_eq!(pinned_first("7.0", "1e-5", 1.0, 0.0), Some(false));
    // Two versions that agree.
    assert_eq!(pinned_first("1.0", "1e-5", 1.0, 1.0), Some(false));
}

#[test]
fn the_comparison_is_strict_and_computed_in_f64() {
    // `0.5 > 0.5` is false: both versions pass.
    assert_eq!(pinned_first("0.5", "0.5", 1.0, 0.4), Some(false));
    assert_eq!(pinned_first("0.5", "0.4999999", 1.0, 0.4), Some(true));
    // 1.1 - 1.0 is 0.10000000000000009 in f64, not 0.1: at that delta the old
    // version passes, and one ulp below it the old version fails.
    assert_eq!(
        pinned_first("1.0", "0.10000000000000009", 1.1, 1.0),
        Some(false)
    );
    assert_eq!(pinned_first("1.0", "0.1", 1.1, 1.0), Some(true));
}

#[test]
fn the_written_subtraction_order_does_not_change_the_answer() {
    for order in [true, false] {
        for pin_first in [true, false] {
            let operands = if pin_first {
                [float("1.0"), other()]
            } else {
                [other(), float("1.0")]
            };
            let written = call(operands, "1e-5", order);
            let reading = ToleranceReading::of(&written);
            assert_eq!(reading.as_ref().map(|r| r.separates(1.0, 0.0)), Some(true));
            assert_eq!(reading.as_ref().map(|r| r.separates(0.5, 0.5)), Some(false));
        }
    }
}

#[test]
fn only_one_float_literal_and_one_other_operand_is_read() {
    let delta = "1e-5";
    assert!(ToleranceReading::of(&call([float("1.0"), float("2.0")], delta, true)).is_none());
    assert!(ToleranceReading::of(&call([other(), other()], delta, true)).is_none());
    let written = call([float("-0.5"), other()], delta, true);
    let reading = ToleranceReading::of(&written);
    assert_eq!(
        reading
            .as_ref()
            .map(|r| (r.owner_call, r.pinned_text.as_str())),
        Some(("f(\"\", \"\")", "-0.5"))
    );
}

#[test]
fn literals_are_read_as_rustc_reads_them() {
    assert_eq!(f64_literal("1.0", false), Some(1.0));
    assert_eq!(f64_literal("1e-5", false), Some(1e-5));
    assert_eq!(f64_literal("1_000.5", true), Some(-1000.5));
    assert_eq!(f64_literal("2.5f64", false), Some(2.5));
    assert_eq!(f64_literal("1.", false), Some(1.0));
    for refused in [
        "1.0f32", "1e999", "1e999f64", "", "f64", "inf", "nan", ".5", "1.0x",
    ] {
        assert_eq!(f64_literal(refused, false), None, "{refused}");
    }
    // An unreadable delta or pin refuses the whole call.
    assert!(ToleranceReading::of(&call([float("1.0"), other()], "1e999", true)).is_none());
    assert!(ToleranceReading::of(&call([float("1.0f32"), other()], "1e-5", true)).is_none());
    assert!(ToleranceReading::of(&call([float("1.0"), other()], "1e-5f32", true)).is_none());
}

#[test]
fn a_value_or_difference_that_is_not_finite_separates_nothing() {
    let plain = call([float("1.0"), other()], "1e-5", true);
    let Some(reading) = ToleranceReading::of(&plain) else {
        return;
    };
    assert!(!reading.separates(f64::NAN, 0.0));
    assert!(!reading.separates(1.0, f64::INFINITY));
    // `1.7e308 - -1.7e308` overflows to infinity.
    let wide = call([float("1.7e308"), other()], "1e-5", true);
    let Some(reading) = ToleranceReading::of(&wide) else {
        return;
    };
    assert!(!reading.separates(-1.7e308, 1.7e308));
}

#[test]
fn a_change_only_f64_arithmetic_tells_apart_separates_nothing() {
    // An owner whose spelled `f64` is really `f32` rounds `1.25000000001` to
    // `1.25`, inside the delta: both versions pass.
    assert_eq!(pinned_first("1.0", "0.25", 1.1, 1.25000000001), Some(false));
    assert_eq!(pinned_first("1.0", "0.25", 1.1, 1.5), Some(true));
    // A value on an `f32` rounding tie is refused, as is one `f32` overflows.
    assert_eq!(
        pinned_first("1.0", "0.25", 1.0, 1.0 + f64::from(f32::EPSILON) / 2.0),
        Some(false)
    );
    assert_eq!(pinned_first("1.0", "0.25", 1.0, 1e300), Some(false));
}
