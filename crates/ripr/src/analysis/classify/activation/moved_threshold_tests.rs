//! Pins for the moved-threshold reading (#19067): which input separates the
//! old and the new comparison, and which edits keep the equality reading.

use super::moved_threshold::ThresholdMove;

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

/// #21839: the input to ask for when the new threshold itself gives one
/// result on both sides.
#[test]
fn a_clamp_names_an_input_beside_its_new_limit() {
    for (before, after, expected) in [
        ("n > 10", "n > 20", Some(11)),
        ("n > 30", "n > 20", Some(30)),
        ("n < 10", "n < 20", Some(10)),
        ("n < 30", "n < 20", Some(29)),
        ("n < 20", "n > 20", Some(21)),
        ("n <= 20", "n >= 20", Some(21)),
        // Only the new limit tells these apart, or nothing does.
        ("n > 20", "n >= 20", None),
        ("n > 19", "n > 20", None),
        ("n >= 21", "n > 20", None),
    ] {
        let named =
            ThresholdMove::read(before, after).and_then(|moved| moved.input_past_the_limit());
        assert_eq!(named, expected, "{before} -> {after}");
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
