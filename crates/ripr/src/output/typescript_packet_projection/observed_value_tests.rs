#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
//! Tests for the observed value a TypeScript repair shape is built from (#16502).

use super::ObservedOwnerValue::{NotWholeOwnerCall, Text};
use super::observed_owner_value;

fn value(observed: &str) -> super::ObservedOwnerValue {
    observed_owner_value(observed, Some("discount"))
}

fn text(value: &str) -> super::ObservedOwnerValue {
    Text(value.to_string())
}

#[test]
fn the_owner_call_and_its_value_preserving_forms_stay_as_written() {
    for observed in [
        "discount(100)",
        "d.discount(100)",
        "(discount(100))",
        "await discount(100)",
        "() => discount(100)",
        "async () => discount(100)",
        "discount(100)!",
        "discount(100) as number",
        "discount(100) satisfies Array<number>",
        "discount(100, 'a > b')",
        "discount(100, /https?:\\/\\//)",
        "result",
        "wrapper.value",
        "() => { discount(100); }",
    ] {
        assert_eq!(value(observed), text(observed), "{observed}");
    }
}

#[test]
fn an_operator_around_the_owner_call_gives_the_owner_call() {
    for (observed, call) in [
        ("discount(100) > 0", "discount(100)"),
        ("discount(100) === 100", "discount(100)"),
        ("discount(50) + 40", "discount(50)"),
        ("!discount(100)", "discount(100)"),
        ("typeof discount(100)", "discount(100)"),
        ("d.discount(100) > 0", "d.discount(100)"),
        ("Math.max(discount(100), 100)", "discount(100)"),
    ] {
        assert_eq!(value(observed), text(call), "{observed}");
    }
}

#[test]
fn comments_are_never_kept() {
    for (observed, clean) in [
        ("discount(50) /* discount(100) */ + 40", "discount(50)"),
        ("discount(/* 100 */ 50)", "discount(50)"),
        ("discount(50) // discount(100)\n", "discount(50)"),
        ("result /* note */", "result"),
        // A line break that ends a statement survives the comment.
        (
            "discount(100, () => { const tier = 'VIP' // active tier\n return tier })",
            "discount(100, () => { const tier = 'VIP'\nreturn tier })",
        ),
        (
            "discount(100, () => { const tier = 'VIP' /* a\nb */ return tier })",
            "discount(100, () => { const tier = 'VIP'\nreturn tier })",
        ),
    ] {
        assert_eq!(value(observed), text(clean), "{observed}");
    }
}

#[test]
fn other_values_that_call_the_owner_are_refused() {
    for observed in [
        "discount(100).toFixed(2)",
        "`${discount(100)}`",
        "discount(100) + discount(50)",
        "Math.round(discount(100) + 1)",
        // Two owner calls are never narrowed to the first (review of #16508).
        "Math.max(discount(100), discount(50))",
        "Math.max(/* primary */ discount(100), discount(50))",
        // `await` and a thunk are not dropped from an operand.
        "await discount(100) > 0",
        "() => discount(100) || 0",
        // A wrapped operand would hide its arguments from the reach verdict.
        "discount(50) as number > 0",
        "(discount(50)) > 0",
        "discount(100) ?? 0 > discount(1)",
        "discount(100) /* note */ / 2",
        "discount(100) /* unterminated",
    ] {
        assert_eq!(value(observed), NotWholeOwnerCall, "{observed}");
    }
}

#[test]
fn without_an_owner_name_only_comments_are_removed() {
    assert_eq!(
        observed_owner_value("discount(100) /* x */ > 0", None),
        text("discount(100) > 0")
    );
    assert_eq!(
        observed_owner_value("discount(100) > 0", None),
        text("discount(100) > 0")
    );
}

/// The projected repair shape (#16502): an operator or a comment around
/// the owner call never reaches the shape, and a value that is not the
/// owner result fails the packet closed.
mod projected_shape {
    use super::super::super::{TargetAssertionShape, typescript_target_assertion_shape};
    use crate::domain::ProbeFamily;

    fn shape(observed: &str) -> TargetAssertionShape {
        typescript_target_assertion_shape(
            &ProbeFamily::Predicate,
            observed,
            Some("total == 100"),
            Some("discount"),
        )
    }

    #[test]
    fn a_compared_call_at_the_boundary_projects_the_call_alone() {
        for observed in ["discount(100) > 0", "!discount(100)", "discount(100)"] {
            assert_eq!(
                shape(observed),
                TargetAssertionShape::Observed {
                    shape: "expect(discount(100)).toBe(expected)".to_string(),
                },
                "{observed}"
            );
        }
    }

    #[test]
    fn a_commented_call_off_the_boundary_fails_closed_without_the_comment() {
        let projected = shape("discount(50) /* discount(100) */ + 40");
        assert!(
            matches!(
                &projected,
                TargetAssertionShape::Unreachable { observed_call, .. }
                    if observed_call == "discount(50)"
            ),
            "{projected:?}"
        );
        assert!(projected.packet_ineligibility_reason().is_some());
        assert!(!projected.shape().contains("/* discount"), "{projected:?}");
    }

    #[test]
    fn a_value_that_is_not_the_owner_result_offers_no_concrete_shape() {
        for observed in [
            "discount(100).toFixed(2)",
            "`${discount(100)}`",
            "discount(50) as number > 0",
            "await discount(100) > 0",
        ] {
            let projected = shape(observed);
            assert_eq!(
                projected,
                TargetAssertionShape::NotWholeOwnerCall {
                    shape: "expect(discount(/* boundary input for total == 100 */))\
                            .toBe(expected)"
                        .to_string(),
                    owner: "discount".to_string(),
                },
                "{observed}"
            );
            assert!(projected.packet_ineligibility_reason().is_some());
            assert!(projected.boundary_stop_condition().is_some());
        }
    }
}
