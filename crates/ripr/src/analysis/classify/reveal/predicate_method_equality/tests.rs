//! #17872: which equalities read the owner only through a boolean test.

use super::*;

#[test]
fn a_boolean_test_of_the_owner_result_is_found_on_either_side() {
    for assertion in [
        "assert_eq!(size(n).is_empty(), want.is_empty());",
        "assert_eq!(want.is_empty(), size(n).is_empty());",
        "assert_eq!(size(100).is_positive(), true);",
        "assert_eq!(!size(100).is_positive(), false);",
        "assert_eq!((size(100).is_positive()), true);",
        "assert_eq!(size(100).unwrap().is_some(), true);",
        "assert_eq!(crate::size(100) . is_empty (), false);",
        "assert!(size(100).is_empty() == false);",
    ] {
        assert!(
            equality_reads_owner_through_boolean_test(assertion, "size", true),
            "{assertion}"
        );
    }
}

#[test]
fn other_reads_of_the_owner_result_keep_their_reading() {
    for assertion in [
        // The value itself, or a method that is not a boolean test.
        "assert_eq!(size(100), 1);",
        "assert_eq!(size(100).len(), 3);",
        "assert_eq!(size(100).max(5), 5);",
        "assert_eq!(size(100).island(), 5);",
        "assert_eq!(size(100).is_(), 5);",
        // A boolean test that takes an argument compares with it.
        "assert_eq!(size(100).is_multiple_of(2), true);",
        // The boolean test is on the other operand only.
        "assert_eq!(size(100), want.is_empty());",
        // The owner call is an argument elsewhere, not the tested value.
        "assert_eq!(names.is_empty(), size(100) == 1);",
        // The call is only inside a string.
        "assert_eq!(\"size(1).is_empty()\", text);",
        // Not an equality.
        "assert!(size(100).is_positive());",
    ] {
        assert!(
            !equality_reads_owner_through_boolean_test(assertion, "size", true),
            "{assertion}"
        );
    }
}

#[test]
fn an_owner_that_is_the_boolean_test_is_the_value_under_test() {
    // `is_stable` is the changed method: its result is what the test pins.
    assert!(!equality_reads_owner_through_boolean_test(
        "assert_eq!(v.is_stable(), true);",
        "is_stable",
        false
    ));
    // A further boolean test of that result is still one.
    assert!(equality_reads_owner_through_boolean_test(
        "assert_eq!(v.is_stable().is_some(), true);",
        "is_stable",
        false
    ));
}
