//! Pins for the moved-threshold reading (#19067): which input separates the
//! old and the new comparison, and which edits keep the equality reading.

use super::moved_threshold::{MovedLimitValues, ThresholdMove, values_of_edit};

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
        // The limit written on the left (#21954).
        ("10 <= score", "11 <= score", 10),
        ("if 10 < score {", "if 11 < score {", 11),
        ("70 >= score", "71 >= score", 71),
        ("10 <= score", "score >= 11", 10),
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
        (
            "operator only, limit on the left",
            "70 < score",
            "70 <= score",
        ),
        ("mirrored rewrite", "10 <= score", "score > 9"),
        ("a shift", "1 << score", "2 << score"),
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
        (
            "guarded, limit on the left",
            "70 <= score && on",
            "71 <= score && on",
        ),
        ("literals on both sides", "70 <= 80", "71 <= 80"),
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
    values_of_edit(before, after, listed.iter().copied(), true, |_| true)
        .and_then(|values| Some((values.asked?, values.new_limit)))
}

#[test]
fn a_moved_limit_whose_new_value_is_not_the_input_asked_for_names_both() {
    for (before, after, listed, expected) in [
        ("n >= 100", "n >= 200", &["n == 100"][..], (100, 200)),
        // The check chose another input than the first separating one.
        ("n >= 10", "n >= 12", &["n == 11"], (11, 12)),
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
        // The new limit works too, whatever input the check chose.
        ("n >= 200", "n >= 100", &["n == 150"]),
        ("n >= 100", "n > 200", &["n == 100"]),
        ("n >= 100", "n > 200", &[]),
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

/// `if n >= <new> { return 10; } n`, moved from `n >= 10`: both branches
/// return 10 for the input 10.
fn capped(after: &str, listed: &[&str], only_change: bool) -> Option<MovedLimitValues> {
    values_of_edit(
        "n >= 10",
        after,
        listed.iter().copied(),
        only_change,
        |value| value != 10,
    )
}

#[test]
fn an_input_where_both_branches_return_the_same_is_never_named() {
    let asked = |after: &str| capped(after, &[], true).map(|values| values.asked);
    assert_eq!(asked("n >= 12"), Some(Some(11)));
    // 10 is the only input the two lines treat differently.
    assert_eq!(asked("n >= 11"), Some(None));
    // The other way round, the new limit itself is such an input.
    let lowered = values_of_edit(
        "n >= 12",
        "n >= 10",
        ["n == 11"].into_iter(),
        true,
        |value| value != 10,
    );
    assert_eq!(
        lowered.map(|values| (values.asked, values.new_limit)),
        Some((Some(11), 10))
    );
}

#[test]
fn a_function_that_changed_elsewhere_is_read_only_from_the_listed_input() {
    assert_eq!(capped("n >= 12", &[], false), None);
    assert_eq!(
        capped("n >= 12", &["n == 11"], false).map(|values| values.asked),
        Some(Some(11))
    );
}
