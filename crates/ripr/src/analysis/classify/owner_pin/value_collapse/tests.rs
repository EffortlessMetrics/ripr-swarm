use super::{bare_owner_call, changed_part_may_collapse};

#[test]
fn a_collapsing_step_around_the_changed_part_is_found() {
    for (expression, before) in [
        // The issue's cases.
        (
            "from_usize(current + 2).max(Some(9)).unwrap()",
            "from_usize(current + 1).max(Some(9)).unwrap()",
        ),
        (
            "from_usize(current + 2).min(Some(2)).unwrap()",
            "from_usize(current + 1).min(Some(2)).unwrap()",
        ),
        (
            "from_usize(current.saturating_sub(2)).unwrap()",
            "from_usize(current.saturating_sub(1)).unwrap()",
        ),
        (
            "from_usize(current % 4).unwrap()",
            "from_usize(current % 2).unwrap()",
        ),
        ("current.saturating_sub(2)", "current.saturating_sub(1)"),
        // A function form, a predicate and a length of the changed value.
        (
            "std::cmp::max(lookup(key + 2), 9)",
            "std::cmp::max(lookup(key + 1), 9)",
        ),
        ("lookup(key + 2).is_some()", "lookup(key + 1).is_some()"),
        ("names(count + 2).len()", "names(count + 1).len()"),
        ("lookup(key + 2).clamp(0, 9)", "lookup(key + 1).clamp(0, 9)"),
        // The change removed or added the step itself.
        ("lookup(key)", "lookup(key).min(4)"),
        ("lookup(key).min(4)", "lookup(key)"),
        // Two statements do not parse as one tail: searched whole.
        (
            "let a = lookup(key + 2); a.max(9)",
            "let a = lookup(key + 1); a.max(9)",
        ),
    ] {
        assert!(
            changed_part_may_collapse(expression, before),
            "{expression}"
        );
    }
}

#[test]
fn a_change_beside_or_outside_a_collapsing_step_is_not() {
    for (expression, before) in [
        ("lookup(key + 2).unwrap()", "lookup(key + 1).unwrap()"),
        ("current + 2", "current + 1"),
        ("Some(current * 3)", "Some(current * 2)"),
        // #18209: the whole tail is rewritten, so no changed part sits
        // inside a step (rust-verdict-corpus `tokens-long-flag-strip-prefix`
        // and `idiom-out-of-line-test-module`).
        ("2 <= name.len()", "name.len() >= 2"),
        (
            "(hi - lo).abs()",
            "if hi >= lo { hi - lo } else { lo - hi }",
        ),
        // The collapsing call is a sibling operand, not around the change.
        ("current.max(9) + 2", "current.max(9) + 1"),
        (
            "lookup(key.len()) + offset(2)",
            "lookup(key.len()) + offset(1)",
        ),
        // A name that only contains a collapsing one.
        ("maximum(current + 2)", "maximum(current + 1)"),
        ("current.this_min + 2", "current.this_min + 1"),
        // A `%` inside a string is not the operator.
        (
            "label(\"100%\", current + 2)",
            "label(\"100%\", current + 1)",
        ),
    ] {
        assert!(
            !changed_part_may_collapse(expression, before),
            "{expression}"
        );
    }
}

#[test]
fn a_bare_owner_call_is_read_only_when_a_path_alone_precedes_the_name() {
    for (operand, call) in [
        ("delay_ms(0)", Some("delay_ms(0)")),
        (" krate::delay_ms(0) ", Some("delay_ms(0)")),
        (
            "crate::retry::delay_ms(0).unwrap()",
            Some("delay_ms(0).unwrap()"),
        ),
        ("delay_ms (0)", Some("delay_ms (0)")),
        // A receiver, a wrapper, a borrow, a parenthesis or another name.
        ("policy(1).delay_ms(0)", None),
        ("wrap(delay_ms(0))", None),
        ("&delay_ms(0)", None),
        ("(delay_ms(0))", None),
        ("my_delay_ms(0)", None),
        ("other::my_delay_ms(0)", None),
        ("delay_ms", None),
        ("-delay_ms(0)", None),
    ] {
        assert_eq!(bare_owner_call(operand, "delay_ms"), call, "{operand}");
    }
}
