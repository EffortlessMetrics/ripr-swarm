use super::arm_body_change_is_conditional;

#[test]
fn a_change_inside_a_branch_of_the_arm_body_is_conditional() {
    for (current, before) in [
        // The issue's case: the edit sits in the `else` branch.
        (
            "Kind::A => if strict { 10 } else { 21 },",
            "Kind::A => if strict { 10 } else { 20 },",
        ),
        // Either branch: which one a call takes is not read here.
        (
            "Kind::A => if strict { 11 } else { 20 },",
            "Kind::A => if strict { 10 } else { 20 },",
        ),
        // The branch condition itself.
        (
            "Some(0) => if cap > 4 { 10 } else { 20 },",
            "Some(0) => if cap > 3 { 10 } else { 20 },",
        ),
        // A short-circuit operand, a closure and a skipping combinator.
        (
            "Kind::A => strict && cap > 4,",
            "Kind::A => strict && cap > 3,",
        ),
        (
            "Kind::A => items.iter().map(|item| item + 2).sum(),",
            "Kind::A => items.iter().map(|item| item + 1).sum(),",
        ),
        (
            "Kind::A => fallback.unwrap_or(21),",
            "Kind::A => fallback.unwrap_or(20),",
        ),
        // A nested match in the body.
        (
            "Kind::A => match wide { true => Some(8), false => Some(5) },",
            "Kind::A => match wide { true => Some(9), false => Some(5) },",
        ),
    ] {
        assert!(arm_body_change_is_conditional(current, before), "{current}");
    }
}

#[test]
fn a_change_the_arm_always_evaluates_is_not_conditional() {
    for (current, before) in [
        ("Kind::A => 11,", "Kind::A => 10,"),
        ("Kind::A => cap + 11,", "Kind::A => cap + 10,"),
        ("Some(0) => Some(5),", "Some(0) => Some(1),"),
        ("_ => Err(Error::Wide(2)),", "_ => Err(Error::Wide(1)),"),
        // The changed operand is outside the unchanged branch.
        (
            "Kind::A => (if strict { 10 } else { 20 }) + 2,",
            "Kind::A => (if strict { 10 } else { 20 }) + 1,",
        ),
        // Only a comment changed: the body is the same value.
        (
            "Kind::A => if strict { 10 } else { 20 }, // new",
            "Kind::A => if strict { 10 } else { 20 }, // old",
        ),
        // A body that opens a block on the arm line names no branch here.
        ("Kind::A => {", "Kind::B => {"),
    ] {
        assert!(
            !arm_body_change_is_conditional(current, before),
            "{current}"
        );
    }
}

#[test]
fn an_unreadable_old_line_reads_the_whole_current_body() {
    // The old text is not this arm (a head cut, another pattern, two
    // arms): any conditional text in the current body refuses.
    for before in [
        "Kind::A =>",
        "Kind::B => if strict { 10 } else { 20 },",
        "Kind::A => 1, Kind::B => 2,",
    ] {
        assert!(
            arm_body_change_is_conditional("Kind::A => if strict { 10 } else { 21 },", before),
            "{before}"
        );
        assert!(
            !arm_body_change_is_conditional("Kind::A => 21,", before),
            "{before}"
        );
    }
}

#[test]
fn a_change_inside_a_value_collapsing_step_of_the_arm_body_is_unconfirmed() {
    for (current, before) in [
        // `cap.min(10)` to `cap.min(11)` returns `cap` on both versions for
        // a small `cap`.
        ("Kind::A => cap.min(11),", "Kind::A => cap.min(10),"),
        (
            "Kind::A => cap.saturating_sub(2),",
            "Kind::A => cap.saturating_sub(1),",
        ),
        ("Kind::A => (cap + 2) % 4,", "Kind::A => (cap + 1) % 4,"),
        // The step itself is added.
        ("Kind::A => cap.min(10),", "Kind::A => cap,"),
    ] {
        assert!(arm_body_change_is_conditional(current, before), "{current}");
    }
    for (current, before) in [
        // No collapsing step around the change.
        ("Kind::A => cap + 11,", "Kind::A => cap + 10,"),
        // The step is a sibling operand of the change.
        ("Kind::A => cap.min(10) + 2,", "Kind::A => cap.min(10) + 1,"),
        // A rewrite of the whole body is not localized.
        (
            "Kind::A => base.abs(),",
            "Kind::A => if base < 0 { -base } else { base },",
        ),
    ] {
        assert!(
            !arm_body_change_is_conditional(current, before),
            "{current}"
        );
    }
}

#[test]
fn a_rewrite_of_the_whole_body_is_not_conditional() {
    for (current, before) in [
        // `field_match_selector`'s direct record selector: every run of the
        // arm evaluates the new body.
        (
            "Some(ms) => u64::try_from(ms.div_ceil(1000)).unwrap_or(u64::MAX).max(1),",
            "Some(ms) => 1,",
        ),
        ("Kind::A => if strict { 10 } else { 21 },", "Kind::A => 7,"),
    ] {
        assert!(
            !arm_body_change_is_conditional(current, before),
            "{current}"
        );
    }
    // An edit inside the fallback argument is still localized.
    assert!(arm_body_change_is_conditional(
        "Some(ms) => u64::try_from(ms).unwrap_or(2),",
        "Some(ms) => u64::try_from(ms).unwrap_or(1),",
    ));
}

#[test]
fn a_rewrite_that_keeps_the_old_value_in_a_skippable_place_is_conditional() {
    // #19182: a run through the kept branch, fallback or operand returns
    // the old value on both versions.
    for (current, before) in [
        ("Kind::A => if strict { 7 } else { 21 },", "Kind::A => 7,"),
        ("Kind::A => if strict { 21 } else { 7 },", "Kind::A => 7,"),
        ("Kind::A => fallback.unwrap_or(7),", "Kind::A => 7,"),
        (
            "Kind::A => match wide { true => cap + 1, false => 9 },",
            "Kind::A => cap + 1,",
        ),
        ("Kind::A => strict && ready,", "Kind::A => ready,"),
    ] {
        assert!(arm_body_change_is_conditional(current, before), "{current}");
    }
    // The old value kept where every run evaluates it, or only as part of
    // another literal, leaves the rewrite credited.
    for (current, before) in [
        ("Kind::A => 7 + cap,", "Kind::A => 7,"),
        ("Kind::A => if strict { 70 } else { 21 },", "Kind::A => 7,"),
        ("Kind::A => helper(7),", "Kind::A => 7,"),
    ] {
        assert!(
            !arm_body_change_is_conditional(current, before),
            "{current}"
        );
    }
}
