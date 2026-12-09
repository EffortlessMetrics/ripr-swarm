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
