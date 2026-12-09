#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::literals_equal;

#[test]
fn python_bool_numeric_equality_and_inequality() {
    assert_eq!(literals_equal("True", "1"), Some(true));
    assert_eq!(literals_equal("1", "True"), Some(true));
    assert_eq!(literals_equal("True", "1.0"), Some(true));
    assert_eq!(literals_equal("False", "0"), Some(true));
    assert_eq!(literals_equal("0", "False"), Some(true));
    assert_eq!(literals_equal("True", "2"), Some(false));
    assert_eq!(literals_equal("2", "True"), Some(false));
}

#[test]
fn an_int_spelling_its_float_spelling_above_two_to_the_53rd() {
    // Python stores `9007199254740993.0` as `...992`, so the int spelling
    // and the float spelling are unequal; `...994.0` is exact.
    assert_eq!(
        literals_equal("9007199254740993", "9007199254740993.0"),
        Some(false)
    );
    assert_eq!(
        literals_equal("9007199254740994", "9007199254740994.0"),
        Some(true)
    );
    assert_eq!(
        literals_equal("9007199254740992", "9007199254740992.0"),
        Some(true)
    );
    assert_eq!(literals_equal("4", "4.0"), Some(true));
}

#[test]
fn a_float_spelling_is_the_nearest_double_not_its_digits() {
    // Python: `9007199254740992 == 9007199254740993.0` is True, because
    // the float spelling is the double `...992`, and the int is exact.
    assert_eq!(
        literals_equal("9007199254740992", "9007199254740993.0"),
        Some(true)
    );
    assert_eq!(
        literals_equal("9007199254740993.0", "9007199254740992"),
        Some(true)
    );
    assert_eq!(
        literals_equal("9007199254740996", "9007199254740995.0"),
        Some(true)
    );
    assert_eq!(
        literals_equal("-9007199254740992", "-9007199254740993.0"),
        Some(true)
    );
    assert_eq!(
        literals_equal("9007199254740993", "9007199254740993.0"),
        Some(false)
    );
    assert_eq!(literals_equal("4", "4.5"), Some(false));
    assert_eq!(literals_equal("0", "-0.0"), Some(true));
    // Two float spellings of one double are equal, and two doubles are
    // not. A float spelling past the last double is not compared, whether
    // the two differ or are spelled alike: each names the same double,
    // infinity.
    let beyond = |digit: char| format!("1{}{digit}.0", "0".repeat(308));
    assert_eq!(literals_equal(&beyond('1'), &beyond('2')), None);
    assert_eq!(literals_equal(&beyond('1'), &beyond('1')), None);
    assert_eq!(
        literals_equal("0.1", "0.1000000000000000055511151231257827"),
        Some(true)
    );
    assert_eq!(literals_equal("-0.0", "0.0"), Some(true));
    assert_eq!(literals_equal("0.1", "0.2"), Some(false));
    // Past every `u128`, the double is still compared exactly.
    assert_eq!(
        literals_equal(
            "1000000000000000019884624838656",
            "1000000000000000000000000000000.0"
        ),
        Some(true)
    );
    assert_eq!(
        literals_equal(
            "1000000000000000000000000000000",
            "1000000000000000000000000000000.0"
        ),
        Some(false)
    );
}
