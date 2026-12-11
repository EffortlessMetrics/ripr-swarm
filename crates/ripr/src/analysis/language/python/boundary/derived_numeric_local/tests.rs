use super::{Step, apply};

#[test]
fn certain_results_are_computed() {
    assert_eq!(apply("1", &[]), Some("1".to_string()));
    assert_eq!(apply("\"kb\"", &[]), Some("\"kb\"".to_string()));
    assert_eq!(apply("1", &[Step::Float, Step::Abs]), Some("1".to_string()));
    assert_eq!(
        apply("-3", &[Step::Float, Step::Abs]),
        Some("3".to_string())
    );
    assert_eq!(apply("-2.5", &[Step::Abs]), Some("2.5".to_string()));
    assert_eq!(apply("7", &[Step::Int]), Some("7".to_string()));
}

#[test]
fn uncertain_results_are_refused() {
    // Truncation, string parsing, booleans and other spellings are not read.
    assert_eq!(apply("1.5", &[Step::Int]), None);
    assert_eq!(apply("\"1\"", &[Step::Float]), None);
    assert_eq!(apply("True", &[Step::Abs]), None);
    assert_eq!(apply("1e3", &[Step::Float]), None);
    assert_eq!(apply("0x10", &[Step::Int]), None);
    assert_eq!(apply("limit", &[Step::Abs]), None);
}

#[test]
fn float_of_an_integer_is_read_only_on_an_exact_round_trip() {
    // `int(float(9007199254740993))` is `9007199254740992` in Python.
    let through_float = [Step::Float, Step::Int];
    assert_eq!(apply("9007199254740993", &through_float), None);
    assert_eq!(apply("-9007199254740993", &[Step::Float]), None);
    assert_eq!(apply("7", &through_float), Some("7".to_string()));
    assert_eq!(
        apply("9007199254740992", &through_float),
        Some("9007199254740992".to_string())
    );
    assert_eq!(
        apply("1152921504606846976", &[Step::Float]),
        Some("1152921504606846976".to_string())
    );
    // Without `float` the integer is exact at any size.
    assert_eq!(
        apply("9007199254740993", &[Step::Int, Step::Abs]),
        Some("9007199254740993".to_string())
    );
    assert_eq!(apply("9".repeat(60).as_str(), &[Step::Float]), None);
}
