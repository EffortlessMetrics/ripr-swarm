//! Each method that is read gives what the standard library gives.

use super::{Operand, method, parsed, tried};

fn int(value: impl Into<i128>, ty: &'static str) -> Operand {
    Operand::Int {
        value: value.into(),
        ty: Some(ty),
    }
}

/// Each method of `$ty` beside the evaluation of it, for each value.
macro_rules! assert_counts_alike {
    ($ty:ident, $values:expr, [$($name:ident),+]) => {
        for value in $values {
            $(assert_eq!(
                method(stringify!($name), &int(value, stringify!($ty)), &[]),
                Some(int(value.$name(), "u32")),
                "{value}{}.{}()", stringify!($ty), stringify!($name)
            );)+
        }
    };
}

#[test]
fn bit_counts_are_those_of_the_type() {
    assert_counts_alike!(
        u8,
        [0_u8, 1, 6, 0x80, 0xff],
        [
            count_ones,
            count_zeros,
            leading_zeros,
            trailing_zeros,
            leading_ones,
            trailing_ones
        ]
    );
    assert_counts_alike!(
        i32,
        [0_i32, 1, -1, 40, i32::MIN, i32::MAX],
        [
            count_ones,
            count_zeros,
            leading_zeros,
            trailing_zeros,
            leading_ones,
            trailing_ones
        ]
    );
    // Its width is that of the target.
    assert_eq!(method("leading_zeros", &int(1, "usize"), &[]), None);
}

#[test]
fn rotations_and_overflows_wrap_at_the_width() {
    for value in [0_i8, 1, -1, 100, i8::MIN] {
        for by in [0_u32, 1, 3, 8, 11] {
            for (name, expected) in [
                ("rotate_left", value.rotate_left(by)),
                ("rotate_right", value.rotate_right(by)),
            ] {
                assert_eq!(
                    method(name, &int(value, "i8"), &[int(by, "u32")]),
                    Some(int(expected, "i8")),
                    "{value}.{name}({by})"
                );
            }
        }
        for other in [0_i8, 2, -100, 127] {
            for (name, (expected, past)) in [
                ("overflowing_add", value.overflowing_add(other)),
                ("overflowing_sub", value.overflowing_sub(other)),
                ("overflowing_mul", value.overflowing_mul(other)),
            ] {
                assert_eq!(
                    method(name, &int(value, "i8"), &[int(other, "i8")]),
                    Some(Operand::List(vec![
                        int(expected, "i8"),
                        Operand::Bool(past)
                    ])),
                    "{value}.{name}({other})"
                );
            }
        }
    }
}

#[test]
fn bytes_are_swapped_within_the_type() {
    for value in [0_i32, 1, -2, 0x0102_0304] {
        assert_eq!(
            method("swap_bytes", &int(value, "i32"), &[]),
            Some(int(value.swap_bytes(), "i32"))
        );
    }
}

#[test]
fn a_conversion_fails_where_the_standard_one_does() {
    let ok = |value: Operand| Some(Operand::Outcome(Ok(Box::new(value))));
    let fails = |value: Option<Operand>| matches!(value, Some(Operand::Outcome(Err(_))));
    for text in ["", "7", "-7", "+7", "300", "z1", " 7"] {
        match text.parse::<u8>() {
            Ok(value) => assert_eq!(parsed(text, "u8", None), ok(int(value, "u8")), "{text}"),
            Err(_) => assert!(fails(parsed(text, "u8", None)), "{text}"),
        }
        match i32::from_str_radix(text, 36) {
            Ok(value) => assert_eq!(
                parsed(text, "i32", Some(36)),
                ok(int(value, "i32")),
                "{text}"
            ),
            Err(_) => assert!(fails(parsed(text, "i32", Some(36))), "{text}"),
        }
    }
    assert_eq!(tried(255, "u8"), ok(int(255, "u8")));
    assert!(fails(tried(256, "u8")));
    assert!(fails(tried(-1, "usize")));
    // A 32-bit target refuses what a 64-bit one takes.
    assert_eq!(tried(i128::from(u32::MAX) + 1, "usize"), None);
    assert_eq!(parsed("4294967296", "usize", None), None);
}
