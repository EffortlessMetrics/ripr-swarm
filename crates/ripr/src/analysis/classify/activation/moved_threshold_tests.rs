//! Pins for the moved-threshold reading (#19067): which input separates the
//! old and the new comparison, and which edits keep the equality reading.

use super::moved_threshold::{ThresholdMove, values_of_edit};

fn separating(before: &str, after: &str) -> Option<i128> {
    ThresholdMove::read(before, after)?.separating_input()
}

#[test]
fn a_moved_threshold_names_an_input_the_two_lines_treat_differently() {
    for (before, after, expected) in [
        ("score >= 70", "score >= 71", 70),
        ("score >= 71", "score >= 70", 70),
        ("score > 70", "score > 71", 71),
        ("score <= 70", "score <= 71", 71),
        ("score < 70", "score < 71", 70),
        ("score >= 70", "score >= 80", 70),
        ("score > 100", "score > 102", 102),
        // Operator and threshold both edited.
        ("score > 70", "score >= 72", 71),
        ("if score >= -5 {", "if score >= -3 {", -5),
        ("score >= 1_000", "score >= 2_000", 1000),
    ] {
        assert_eq!(
            separating(before, after),
            Some(expected),
            "{before} -> {after}"
        );
        let moved = ThresholdMove::read(before, after);
        assert!(
            moved.is_some_and(|moved| moved.separates(expected)),
            "{before} -> {after}"
        );
    }
}

#[test]
fn the_new_threshold_of_an_inclusive_move_does_not_separate() {
    let moved = ThresholdMove::read("score >= 70", "score >= 71");
    assert!(moved.as_ref().is_some_and(|moved| !moved.separates(71)));
    assert!(moved.as_ref().is_some_and(|moved| !moved.separates(69)));
    assert_eq!(
        moved.map(|moved| moved.comparison_at(70)),
        Some("score >= 70".to_string())
    );
}

#[test]
fn edits_that_are_not_a_moved_threshold_keep_the_equality_reading() {
    for (why, before, after) in [
        ("operator only", "score > 70", "score >= 70"),
        ("agrees on every integer", "amount >= 100", "amount > 99"),
        ("agrees on every integer", "amount < 100", "amount <= 99"),
        ("agrees on every integer", "amount > 99", "amount >= 100"),
        ("equality", "score == 70", "score == 71"),
        ("inequality", "score != 70", "score != 71"),
        ("flipped direction", "score > 70", "score < 71"),
        ("another operand", "score >= 70", "total >= 71"),
        ("suffixed literal", "score >= 70u8", "score >= 71u8"),
        ("float literal", "score >= 70.0", "score >= 71.0"),
        ("named bound", "score >= LIMIT", "score >= 71"),
        ("computed literal", "score >= 70", "score > 70 + 1"),
        ("guarded", "score >= 70 && on", "score >= 71 && on"),
        ("reversed operands", "70 <= score", "71 <= score"),
    ] {
        assert_eq!(
            separating(before, after),
            None,
            "{why}: {before} -> {after}"
        );
    }
}

/// #22981: (the input a test should use, the new limit) when the new limit is
/// not that input.
fn values(before: &str, after: &str, listed: &[&str]) -> Option<(i128, i128)> {
    values_of_edit(before, after, listed.iter().copied())
        .map(|values| (values.asked, values.new_limit))
}

#[test]
fn a_moved_limit_whose_new_value_is_not_the_input_asked_for_names_both() {
    for (before, after, listed, expected) in [
        ("n >= 100", "n >= 200", &["n == 100"][..], (100, 200)),
        // The check chose another input than the first separating one.
        ("n >= 10", "n >= 12", &["n == 11"], (11, 12)),
        ("n >= 200", "n >= 100", &["n == 150"], (150, 100)),
        // A test already uses the input, so the finding lists none.
        ("n >= 100", "n >= 200", &[], (100, 200)),
        // A listed value of another operand is not this comparison's input.
        ("n >= 100", "n >= 200", &["m == 200"], (100, 200)),
        ("n >= -5", "n >= -3", &["n == -5"], (-5, -3)),
    ] {
        assert_eq!(
            values(before, after, listed),
            Some(expected),
            "{before} -> {after}, {listed:?}"
        );
    }
}

#[test]
fn a_new_limit_that_is_the_input_asked_for_names_nothing() {
    for (before, after, listed) in [
        ("n > 100", "n >= 100", &["n == 100"][..]),
        ("n >= 100", "n > 100", &[]),
        ("n >= 200", "n >= 100", &["n == 100"]),
        ("n >= 200", "n >= 100", &[]),
        // The finding itself asks for the new limit.
        ("n >= 100", "n >= 200", &["n == 200"]),
        // Not two plain-integer limits of one operand.
        ("n >= 100", "n >= LIMIT", &["n == LIMIT"]),
        ("n >= 100", "m >= 200", &["m == 200"]),
        // The same result for every integer.
        ("n >= 100", "n > 99", &[]),
    ] {
        assert_eq!(
            values(before, after, listed),
            None,
            "{before} -> {after}, {listed:?}"
        );
    }
}
