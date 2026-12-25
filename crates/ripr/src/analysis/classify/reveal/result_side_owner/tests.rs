use super::observes_owner_result_side;

#[test]
fn result_side_checks_on_a_bare_owner_call_observe_it() {
    for assertion in [
        "assert!(check(10).is_err());",
        "assert!(check(9).is_ok());",
        "assert!(!check(9).is_err());",
        "assert!((check(9)).is_ok())",
        "assert!(check(9).is_ok(), \"below the limit\");",
        "assert!(find(3).is_none());",
        "assert!(matches!(check(10), Err(_)));",
        "assert!(matches!(check(9), Ok(..)));",
    ] {
        assert!(
            observes_owner_result_side(assertion, "check")
                || observes_owner_result_side(assertion, "find"),
            "{assertion}"
        );
    }
}

#[test]
fn other_results_and_other_shapes_observe_nothing() {
    for assertion in [
        // Another function's result, a local, a method and a larger
        // expression are not a bare owner call.
        "assert!(parse(10).is_err());",
        "assert!(result.is_err());",
        "assert!(cfg.check(10).is_err());",
        "assert!(check(10).and(Err(1)).is_err());",
        "assert!(checker(10).is_err());",
        // A pattern with a payload pins more than the side; a comparison is
        // not a result-side check.
        "assert!(matches!(check(10), Err(E::Bad)));",
        "assert!(check(10).is_err() && other());",
        "assert_eq!(check(10).is_err(), true);",
        "debug_assert!(check(10).is_err());",
    ] {
        assert!(
            !observes_owner_result_side(assertion, "check"),
            "{assertion}"
        );
    }
}
